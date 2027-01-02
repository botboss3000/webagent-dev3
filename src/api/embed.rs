//! Embed credentials authorize only the selected agent's caller-owned chat.
//! Host-page configuration never changes agent, account, or tool authority.
// Guest rules (retention days, guest target, forgetting a visitor) are the access crate's.
use super::{
    access, admin_agent_view, bad, conflict, digest, json, key, now, registration, required, uuid,
    Api, ApiError, App, Deserialize, HashMap, HeaderMap, HeaderValue, Json, Mutex, Path, PathBuf,
    Query, Request, Response, Sha256, State, StatusCode, Value,
};
use crate::store::StoreRootExt;
use appcore_client_pass_host as client_pass;
use axum::response::IntoResponse;
use axum::Extension;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::Serialize;
use sha2::Digest;
use std::sync::Arc;
#[cfg(test)]
use webagent_access::widget_trial::Widgets;
use webagent_access::widget_trial::{self, WidgetState};
use webagent_access_host_storage::AccessPolicyStore;
use webagent_access_host_storage::AccessRepositoryStore;
#[cfg(test)]
use webagent_access_host_storage::AccountsInit;
use webagent_accounts_host::group_accounts::GroupAccounts;
use webagent_accounts_host::{AccountsStore, ListedAccount};
pub(crate) use webagent_app_access::guest_rules::{
    agent_owner_tier, forget_visitor, guest_retention_days, guest_target,
};
use webagent_app_access::website_return::{self, widget_state};
use webagent_chat::controls::{Action, Viewer};
use webagent_chat_host_storage::SharedChatStore;
use webagent_notifications_host_storage::UserNotices;
#[derive(Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
struct Config {
    enabled: bool,
    allowed_origins: Vec<String>,
    /// New guests this agent admits per day; the access policy's cap still applies when lower.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    new_guests_per_day: Option<u32>,
    /// Where people go on after joining a chat by a link made on an allowed website: at most one
    /// page of each (docs/shared-conversations.md, "Back to the website").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    return_pages: Vec<String>,
}
/// The trigger rules of an agent's widget (docs/widget-triggers.md): which page events (by
/// name) become suggestions near the widget. Kept apart from `Config` because saving that ends
/// every live widget credential; served publicly in the descriptor, so a rule holds no secret.
#[derive(Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
struct Triggers {
    #[serde(default)]
    rules: Vec<TriggerRule>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TriggerRule {
    /// Stable id; a newer suggestion of the same rule replaces the older one.
    id: String,
    /// The event name the page sends (`WebAgentWidget.trigger`, `data-wa-trigger`,
    /// `data-wa-view`).
    event: String,
    /// `template` (fill `template`) or `agent` (the agent writes it from `guidance`).
    #[serde(default = "template")]
    text: String,
    /// The suggestion text; `{{field}}` takes a declared field's value.
    template: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    guidance: Option<String>,
    /// The only page data the rule accepts; anything else the page sends is dropped.
    #[serde(default)]
    fields: Vec<TriggerField>,
    /// How long an untapped suggestion stays: `page`, `visit` or `days`.
    #[serde(default = "visit")]
    lifetime: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    days: Option<u32>,
    /// Seconds before the rule may fire again for this visitor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cooldown_seconds: Option<u32>,
    /// Fire at most once per visitor (per browser).
    #[serde(default)]
    once_per_visitor: bool,
    /// Fire the event without any site code: the loader watches the page for this.
    #[serde(default, rename = "match", skip_serializing_if = "Option::is_none")]
    on_page: Option<TriggerMatch>,
}
/// A no-code rule: what on the page fires the rule's event (docs/widget-triggers.md).
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TriggerMatch {
    /// `click` (an element matching `selector`/`text`), `view` (such an element in view for
    /// `seconds`), `load` (a page whose address matches `url`) or `datalayer` (a
    /// `dataLayer.push` whose `event` is `datalayer_event`).
    on: String,
    /// A CSS selector, up to 200 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selector: Option<String>,
    /// Text the element must contain (case-insensitive), up to 100 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    /// Text the page address (path and query) must contain, up to 200 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    /// Seconds in view for `view` (0-600, default 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    seconds: Option<u32>,
    /// The data-layer event name for `datalayer`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    datalayer_event: Option<String>,
}
impl TriggerMatch {
    fn validate(&self) -> std::result::Result<(), &'static str> {
        let short = |value: &Option<String>, max: usize| {
            value
                .as_ref()
                .is_none_or(|v| !v.trim().is_empty() && v.chars().count() <= max)
        };
        if !short(&self.selector, 200) || !short(&self.text, 100) || !short(&self.url, 200) {
            return Err("match selector, text and url must be short and not empty");
        }
        if self.seconds.is_some_and(|s| s > 600) {
            return Err("match seconds is at most 600");
        }
        match self.on.as_str() {
            "click" | "view" if self.selector.is_some() || self.text.is_some() => Ok(()),
            "load" if self.url.is_some() => Ok(()),
            "datalayer"
                if self
                    .datalayer_event
                    .as_deref()
                    .is_some_and(|e| !e.is_empty() && e.len() <= 64) =>
            {
                Ok(())
            }
            _ => Err("match needs on click or view with a selector or text, load with a url, or datalayer with a datalayer_event"),
        }
    }
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TriggerField {
    name: String,
    /// `text` or `number`.
    #[serde(default = "text_kind")]
    kind: String,
    /// Characters kept of a text value.
    #[serde(default = "field_length")]
    max_length: u32,
}
fn template() -> String {
    "template".into()
}
fn visit() -> String {
    "visit".into()
}
fn text_kind() -> String {
    "text".into()
}
fn field_length() -> u32 {
    64
}
/// Rules one widget may hold.
const MAX_TRIGGER_RULES: usize = 100;
/// A rule id, event or field name: 1-64 of `a-z`, `0-9`, `_`, `-`, `.`.
fn trigger_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-.".contains(&b))
}
impl Triggers {
    /// Refuse anything a widget must not serve: unknown modes, bad names, placeholders that
    /// name no declared field, oversized text.
    fn validate(&self) -> std::result::Result<(), String> {
        if self.rules.len() > MAX_TRIGGER_RULES {
            return Err(format!("Use at most {MAX_TRIGGER_RULES} trigger rules"));
        }
        let mut ids = std::collections::HashSet::new();
        for rule in &self.rules {
            let named = |what: &str| format!("Trigger rule {}: {what}", rule.id);
            if !trigger_name(&rule.id) || !ids.insert(rule.id.as_str()) {
                return Err(format!(
                    "Trigger rule ids must be unique, 1-64 of a-z 0-9 _ - . ({})",
                    rule.id
                ));
            }
            if !trigger_name(&rule.event) {
                return Err(named("the event name must be 1-64 of a-z 0-9 _ - ."));
            }
            if !matches!(rule.text.as_str(), "template" | "agent") {
                return Err(named("text must be template or agent"));
            }
            if rule.template.trim().is_empty() || rule.template.chars().count() > 280 {
                return Err(named("the template must be 1-280 characters"));
            }
            if rule
                .guidance
                .as_ref()
                .is_some_and(|g| g.chars().count() > 1000)
            {
                return Err(named("guidance is at most 1000 characters"));
            }
            if rule.fields.len() > 16 {
                return Err(named("at most 16 fields"));
            }
            let mut names = std::collections::HashSet::new();
            for field in &rule.fields {
                if !trigger_name(&field.name)
                    || !names.insert(field.name.as_str())
                    || !matches!(field.kind.as_str(), "text" | "number")
                    || !(1..=500).contains(&field.max_length)
                {
                    return Err(named(
                        "fields need unique names, kind text or number, and a max_length of 1-500",
                    ));
                }
            }
            let mut rest = rule.template.as_str();
            while let Some(start) = rest.find("{{") {
                let after = &rest[start + 2..];
                let end = after
                    .find("}}")
                    .ok_or_else(|| named("unclosed {{ in the template"))?;
                if !names.contains(after[..end].trim()) {
                    return Err(named(
                        "the template names a field the rule does not declare",
                    ));
                }
                rest = &after[end + 2..];
            }
            match (rule.lifetime.as_str(), rule.days) {
                ("page" | "visit", None) => {}
                ("days", Some(days)) if (1..=365).contains(&days) => {}
                _ => return Err(named("lifetime is page, visit, or days with days 1-365")),
            }
            if rule.cooldown_seconds.is_some_and(|s| s > 30 * 86_400) {
                return Err(named("cooldown_seconds is at most 30 days"));
            }
            if let Some(on_page) = &rule.on_page {
                on_page.validate().map_err(named)?;
            }
        }
        Ok(())
    }
}
/// The stored trigger rules of agent `id` (none yet: revision 0, no rules).
async fn triggers_record(app: &App, id: &str) -> std::result::Result<Value, ApiError> {
    Ok(admin_agent_view(app, id)
        .await?
        .store
        .get(&format!("agent:{id}:embed_triggers"))
        .await?
        .unwrap_or_else(|| json!({"revision":0,"rules":[]})))
}
pub(super) async fn triggers_get(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    authority(&app, &identity, &id).await?;
    Ok(Json(triggers_record(&app, &id).await?))
}
/// Replace the rules at `expected_revision`; managers only. Live credentials are untouched.
pub(super) async fn triggers_put(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Api {
    authority(&app, &identity, &id).await?;
    let triggers: Triggers = serde_json::from_value(json!({"rules":body["rules"]}))
        .map_err(|error| bad(&format!("Invalid trigger rules: {error}")))?;
    triggers.validate().map_err(|message| bad(&message))?;
    let expected = body["expected_revision"]
        .as_u64()
        .ok_or_else(|| bad("Expected revision required"))?;
    let _guard = app.gate.lock().await;
    if triggers_record(&app, &id).await?["revision"] != expected {
        return Err(conflict("Trigger rules changed"));
    }
    let value = json!({
        "revision": expected.checked_add(1).ok_or_else(|| bad("Revision exhausted"))?,
        "rules": triggers.rules,
    });
    admin_agent_view(&app, &id)
        .await?
        .store
        .put(&format!("agent:{id}:embed_triggers"), &value)
        .await?;
    Ok(Json(value))
}
fn denied() -> ApiError {
    ApiError(StatusCode::FORBIDDEN, "Embedded chat unavailable".into())
}
/// A route that is not on the widget allowlist (`credential_routes.rs`).
fn route_refused() -> ApiError {
    ApiError(
        StatusCode::FORBIDDEN,
        "Not available in the embedded chat".into(),
    )
}
fn unauthorized() -> ApiError {
    ApiError(
        StatusCode::UNAUTHORIZED,
        "Embedded chat authentication required".into(),
    )
}
/// What a visitor sees while the agent owner's widgets are paused (trial over, or the plan has
/// no widgets): settings and chats are kept, so it is "unavailable", not "denied".
fn paused() -> ApiError {
    ApiError(
        StatusCode::SERVICE_UNAVAILABLE,
        "This chat is paused and not available right now. Please check back later.".into(),
    )
}
/// The `account_due` kind whose time is an owner's next widget trial notice.
const WIDGET_TRIAL_DUE: &str = "widget_trial";
/// How often the API looks for widget trial notices that are due.
const WIDGET_TRIAL_TICK: std::time::Duration = std::time::Duration::from_secs(60);
/// How long a notice that could not be written waits before it is tried again (seconds).
const WIDGET_TRIAL_RETRY: u64 = 3600;
/// Refuses a public widget route while the agent owner's widgets are paused.
async fn widget_serves(app: &App, agent: &str) -> std::result::Result<(), ApiError> {
    let (owner, tier) = agent_owner_tier(app, agent).await?;
    if widget_state(app, &owner, tier.as_ref()).await?.serves() {
        Ok(())
    } else {
        Err(paused())
    }
}
/// Whether the widgets of `access`'s agent owner serve now, from the owner tier that access
/// check already read.
async fn widget_serves_for(app: &App, access: &access::authority::LiveAccess) -> bool {
    widget_state(app, &access.agent_owner_id, access.owner_tier.as_ref())
        .await
        .is_ok_and(WidgetState::serves)
}
fn origin_valid(origin: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(origin) else {
        return false;
    };
    matches!(url.scheme(), "https" | "http")
        && url.host_str().is_some_and(|host| !host.contains('*'))
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url.origin().ascii_serialization() == origin
        && (url.scheme() == "https" || matches!(url.host_str(), Some("localhost" | "127.0.0.1")))
}
async fn settings(app: &App, id: &str) -> std::result::Result<Value, ApiError> {
    let scoped = admin_agent_view(app, id).await?;
    let mut value = scoped
        .store
        .get(&format!("agent:{id}:embed"))
        .await?
        .unwrap_or_else(|| json!({"revision":0,"config":{"enabled":false,"allowed_origins":[]}}));
    // The widget's own guest switch is retired (the agent's choice decides): an old record may
    // still hold it until its next save.
    if let Some(config) = value["config"].as_object_mut() {
        config.remove("guest_access");
    }
    Ok(value)
}
/// Whether agent `id`'s widget, whose settings are `config`, admits signed-out visitors: the
/// agent takes visitors (docs/person-limits.md), and its website widget is on. The app's own site
/// serves every agent's widget, one that is off too; there a visitor needs the open app link.
async fn takes_visitors(
    app: &App,
    id: &str,
    config: &Value,
) -> std::result::Result<bool, ApiError> {
    let app_link = config["config"]["enabled"] != true;
    Ok(guest_target(app, id, app_link).await?.is_some())
}
/// Whether `origin` is the app's own site, which every agent's widget serves without listing it.
fn is_app_origin(origin: &str, public: &str) -> bool {
    !origin.is_empty() && origin == public.trim_end_matches('/')
}
/// Whether an administrator owns `agent`; an owner that cannot be read is not one.
async fn administrator_owned(app: &App, agent: &str) -> std::result::Result<bool, ApiError> {
    let (owner, _) = agent_owner_tier(app, agent).await?;
    Ok(match app.store.account_by_id(&owner).await? {
        Some(account) => {
            access::Principal::from_account(&account)?.tier_id == access::ADMINISTRATOR_TIER
        }
        None => false,
    })
}
async fn allowed(app: &App, id: &str, origin: &str) -> std::result::Result<Value, ApiError> {
    if !origin_valid(origin) {
        return Err(denied());
    }
    let value = settings(app, id).await?;
    if is_app_origin(origin, &webagent_webapp::pages::public_origin()) {
        return Ok(value);
    }
    if value["config"]["enabled"] != true
        || !value["config"]["allowed_origins"]
            .as_array()
            .is_some_and(|items| items.iter().any(|o| o == origin))
    {
        return Err(denied());
    }
    Ok(value)
}
async fn authority(app: &App, identity: &Value, id: &str) -> std::result::Result<(), ApiError> {
    let user = identity["_user_id"].as_str().ok_or_else(denied)?;
    if app.store.agent_authority(user, id).await?["can_manage"] != true {
        return Err(denied());
    }
    Ok(())
}
pub(super) async fn config_get(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    authority(&app, &identity, &id).await?;
    let mut value = settings(&app, &id).await?;
    let caller = identity["_user_id"].as_str().unwrap_or("");
    value["widget_plan"] = owner_widget_state(&app, caller, &id).await?.2.view();
    value["install"] = install(&webagent_webapp::pages::public_origin(), &id);
    Ok(Json(value))
}
/// The loader address and the script tag a website adds for agent `id`, from the app's own
/// public address, so nobody has to copy them from a page.
fn install(origin: &str, id: &str) -> Value {
    let loader = format!("{}/web/embed/loader.js", origin.trim_end_matches('/'));
    json!({
        "loader": loader,
        "embed_code": format!("<script src=\"{loader}\" data-agent=\"{id}\" async></script>"),
    })
}
/// The agent's owner, their tier's limits and their widget state, read through `caller`'s
/// access to the agent.
async fn owner_widget_state(
    app: &App,
    caller: &str,
    agent: &str,
) -> std::result::Result<(String, access::OwnerLimits, WidgetState), ApiError> {
    let access = app.store.live_access(caller, agent).await?;
    let state = widget_state(app, &access.agent_owner_id, access.owner_tier.as_ref()).await?;
    let limits = access
        .owner_tier
        .map(|tier| tier.owner_limits)
        .unwrap_or_default();
    Ok((access.agent_owner_id, limits, state))
}
/// Starts the owner's one widget trial now, unless it already started: the `account_due` row
/// for its notices first (only brought earlier), then the account's start, then the row set
/// from the stored start. A failed or racing write costs at worst an early visit. Returns the
/// stored start.
async fn start_widget_trial(
    app: &App,
    owner: &str,
    limits: &access::OwnerLimits,
) -> anyhow::Result<u64> {
    let pool = &app.store.app_pool;
    let at = now();
    if let (_, Some(first)) = widget_trial::due_visit(limits, Some(at), at) {
        webagent_engine::due::earlier(pool, owner, WIDGET_TRIAL_DUE, first).await?;
    }
    let started = app
        .store
        .accounts_repository()
        .start_widget_trial(owner, at)
        .await?;
    let next = widget_trial::due_visit(limits, Some(started), now()).1;
    webagent_engine::due::set(pool, owner, WIDGET_TRIAL_DUE, next).await?;
    Ok(started)
}
pub(super) async fn config_put(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Api {
    authority(&app, &identity, &id).await?;
    let config: Config = serde_json::from_value(body["config"].clone())
        .map_err(|_| bad("Invalid embed configuration"))?;
    if config
        .new_guests_per_day
        .is_some_and(|cap| !(1..=100_000).contains(&cap))
    {
        return Err(bad("New guests per day must be 1 to 100000"));
    }
    if config.allowed_origins.len() > 32
        || config
            .allowed_origins
            .iter()
            .any(|o| o.len() > 256 || !origin_valid(o))
    {
        return Err(bad(
            "Use at most 32 exact HTTPS origins (localhost HTTP allowed)",
        ));
    }
    if !website_return::valid(&config.return_pages, &config.allowed_origins) {
        return Err(bad(
            "A return page must be on an allowed website, one for each, without # in its address",
        ));
    }
    let expected = body["expected_revision"]
        .as_u64()
        .ok_or_else(|| bad("Expected revision required"))?;
    let _guard = app.gate.lock().await;
    let old = settings(&app, &id).await?;
    if old["revision"] != expected {
        return Err(conflict("Embed configuration changed"));
    }
    // Widgets are a plan value of the agent's owner: turning one on starts a trial not yet
    // started and is refused once the trial is over; a widget already on keeps its settings.
    let caller = identity["_user_id"].as_str().unwrap_or("");
    let (owner, limits, mut state) = owner_widget_state(&app, caller, &id).await?;
    if config.enabled {
        if let WidgetState::TrialNotStarted { .. } = state {
            let started = start_widget_trial(&app, &owner, &limits).await?;
            state = WidgetState::of(&limits, Some(started), now());
        } else if !state.may_turn_on() && old["config"]["enabled"] != true {
            return Err(conflict(match state {
                WidgetState::TrialEnded { .. } => {
                    "The agent owner's widget trial has ended; widgets work again on a plan that includes them"
                }
                _ => "The agent owner's plan does not include website chat widgets",
            }));
        }
    }
    let mut value = json!({"revision":expected.checked_add(1).ok_or_else(||bad("Revision exhausted"))?,"config":config});
    admin_agent_view(&app, &id)
        .await?
        .store
        .put(&format!("agent:{id}:embed"), &value)
        .await?;
    value["widget_plan"] = state.view();
    Ok(Json(value))
}
/// The chat files the embed iframe mounts with the `widget` profile.
const WIDGET_CHAT_FILES: [&str; 7] = [
    "chat-footer.json",
    "chat-header.json",
    "chat-messages.json",
    "chat-scroll.json",
    "chat-session.json",
    "chat-sessions.json",
    "chat-shell.json",
];
/// `chat-widget.json` and each chat file for the `widget` profile, resolved for `agent` and
/// holding only the controls `viewer` has there. The visitor has no sign-in cookie, so the
/// descriptor carries these instead of the iframe asking `/config/web/chat/<file>?agent=`.
async fn widget_files(
    app: &App,
    agent: &str,
    viewer: &Viewer,
) -> std::result::Result<(Value, Value), ApiError> {
    let chat = crate::chat_config::chat(&app.store, agent).await?;
    let held = chat.held(viewer);
    let widget = chat
        .file("chat-widget.json", "widget", &held)?
        .map_or_else(|| json!({}), |found| found.document);
    let mut files = serde_json::Map::new();
    for file in WIDGET_CHAT_FILES {
        if let Some(found) = chat.file(file, "widget", &held)? {
            files.insert(file.to_owned(), found.document);
        }
    }
    Ok((widget, Value::Object(files)))
}
/// The line of the agent's description that the chat drawn from `files` shows in its header, else null:
/// a description nobody sees there never leaves the server.
async fn shown_description(
    app: &App,
    agent: &str,
    files: &Value,
) -> std::result::Result<Value, ApiError> {
    let description: Option<String> =
        sqlx::query_scalar("SELECT description FROM agents WHERE id=?")
            .bind(agent)
            .fetch_optional(&admin_agent_view(app, agent).await?.store.agent_pool)
            .await
            .map_err(anyhow::Error::from)?;
    Ok(json!(description.and_then(|text| {
        webagent_webapp::web_config::described_line(&files["chat-header.json"], &text)
    })))
}
pub(super) async fn descriptor(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(args): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> std::result::Result<Response, ApiError> {
    let origin = args.get("origin").map(String::as_str).unwrap_or("");
    let config = allowed(&app, &id, origin).await?;
    if headers
        .get("origin")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|o| o != origin)
    {
        return Err(denied());
    }
    // Inside the app itself every agent's widget opens, whatever the owner's plan; other sites
    // stay paused while the owner's widgets are.
    if !is_app_origin(origin, &webagent_webapp::pages::public_origin()) {
        widget_serves(&app, &id).await?;
    }
    let agent: Option<(String, String, String)> =
        sqlx::query_as("SELECT name,avatar_color,avatar_image FROM agents WHERE id=?")
            .bind(&id)
            .fetch_optional(&admin_agent_view(&app, &id).await?.store.agent_pool)
            .await
            .map_err(anyhow::Error::from)?;
    let name = agent.as_ref().map(|(name, _, _)| name.clone());
    let (avatar_color, avatar_image) = agent
        .map(|(_, color, image)| (color, image))
        .unwrap_or_default();
    // The public descriptor deliberately exposes only what the widget draws: its own profile of
    // chat-widget.json and of each chat file, resolved for this agent. No chat_common, so server
    // behaviour such as the execution mode never reaches an anonymous visitor.
    let (widget, web_chat) = widget_files(&app, &id, &Viewer::visitor()).await?;
    let description = shown_description(&app, &id, &web_chat).await?;
    // The page events this widget turns into suggestions (public by design: no secrets). On the
    // app's own pages the rules would watch the person's other chats and pages, so there they
    // come only from agents an administrator owns (PERSONAL-REACH, docs/widget-triggers.md).
    let triggers = triggers_record(&app, &id).await?;
    let rules = if is_app_origin(origin, &webagent_webapp::pages::public_origin())
        && !administrator_owned(&app, &id).await?
    {
        json!([])
    } else {
        triggers["rules"].clone()
    };
    // The owner's welcome and starter questions (public by design, like the trigger rules), only
    // while the agent's website widget is enabled: an agent without one never shows it here.
    let welcome = if config["config"]["enabled"] == true {
        let scoped = admin_agent_view(&app, &id).await?;
        let stored = webagent_chat::agent_config::read(
            &scoped.store.agent_pool,
            &scoped.store,
            &id,
            webagent_chat::agent_config::WELCOME_DOCUMENT,
        )
        .await?;
        webagent_chat::agent_config::welcome_view(&stored["overlay"]).unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    let visitors = takes_visitors(&app, &id, &config).await?;
    let group = accounts_of(&app, &id).await?;
    let guest_scope = app
        .store
        .accounts_repository()
        .website_guests(&group, origin)
        .await?;
    let website_sign_in = !is_app_origin(origin, &webagent_webapp::pages::public_origin())
        && client_pass::offered(&app, &group).await;
    let mut response = Json(json!({
        "welcome": welcome,
        // Whether somebody without an account may chat here.
        "visitors": visitors,
        // An agent with accounts of its own: its widget has no sign-in.
        "guests_only": !group.is_app(),
        // The client's own page says who is signed in there (docs/website-sign-in.md).
        "sign_in": {"website": website_sign_in},
        // Under what name the browser keeps the guest it has on this website: one for all agents
        // with the same accounts. It says nothing about the group.
        "guest_scope": guest_scope,
        "agent": {"id": id, "name": name, "description": description, "avatar_color": avatar_color, "avatar_image": avatar_image},
        "config": config["config"],
        "triggers": {
            "revision": triggers["revision"],
            "rules": rules,
        },
        "widget": widget,
        "web_chat": web_chat,
        // What a visitor is told before chatting as a guest (docs/guest-accounts.md).
        "guest_notice": if visitors {
            webagent_app_access::guest_archive::guest_notice(&app, &id).await?
        } else {
            Value::Null
        },
    }))
    .into_response();
    response.headers_mut().insert(
        "access-control-allow-origin",
        HeaderValue::from_str(origin).map_err(|_| denied())?,
    );
    response
        .headers_mut()
        .insert("vary", HeaderValue::from_static("Origin"));
    Ok(response)
}
pub(super) async fn page(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(args): Query<HashMap<String, String>>,
) -> std::result::Result<Response, ApiError> {
    let origin = args.get("origin").map(String::as_str).unwrap_or("");
    allowed(&app, &id, origin).await?;
    widget_serves(&app, &id).await?;
    let html = webagent_webapp::pages::web_page("embed/embed.html")
        .await
        .map_err(|_| bad("Embed UI unavailable"))?;
    let mut response = axum::response::Html(html).into_response();
    let csp=format!("default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' data: blob:; connect-src 'self'; frame-ancestors {origin}; base-uri 'self'; form-action 'self'");
    response.headers_mut().insert(
        "content-security-policy",
        HeaderValue::from_str(&csp).map_err(|_| denied())?,
    );
    Ok(response)
}
/// Live embed challenges or credentials one client address may hold for one agent.
const CHALLENGES_PER_CLIENT: usize = 16;
static EMBED_ATTEMPTS: std::sync::OnceLock<
    Mutex<webagent_accounts::Recent<(PathBuf, String, std::net::IpAddr, &'static str)>>,
> = std::sync::OnceLock::new();
async fn rate(
    app: &App,
    agent: &str,
    client: std::net::IpAddr,
    lane: &'static str,
) -> std::result::Result<(), ApiError> {
    // Independent agent/client/operation windows cannot consume native login admission.
    let key = (
        app.store.root.clone(),
        agent.to_owned(),
        webagent_accounts::client_group(client),
        lane,
    );
    let admitted = EMBED_ATTEMPTS
        .get_or_init(|| Mutex::new(webagent_accounts::Recent::default()))
        .lock()
        .await
        .hit(key, 30, 60, now());
    if !admitted {
        return Err(ApiError(
            StatusCode::TOO_MANY_REQUESTS,
            "Try again in one minute".into(),
        ));
    }
    let client = client.to_string();
    // These credentials/challenges are transient, bounded encrypted app records.
    for (prefix, limit) in [
        ("embed:challenge:", 512usize),
        ("embed:credential:", 2048usize),
    ] {
        let records = app.store.list(prefix).await?;
        let mut retained = 0;
        let mut own = 0;
        for doc in records {
            if doc["expires"].as_u64().unwrap_or(0) <= now() {
                let key = if prefix == "embed:challenge:" {
                    doc["challenge_key"].as_str()
                } else {
                    doc["credential_key"].as_str()
                };
                if let Some(key) = key {
                    app.store.delete(key).await?;
                }
            } else if doc["agent_id"].as_str() == Some(agent) {
                retained += 1;
                if doc["client"].as_str() == Some(client.as_str()) {
                    own += 1;
                }
            }
        }
        // One address may hold only a few live challenges, so a handful of senders cannot
        // fill the agent's cap and block real sign-ins.
        if own >= CHALLENGES_PER_CLIENT {
            return Err(ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "Try again in a few minutes".into(),
            ));
        }
        if retained >= limit {
            return Err(ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "Too many active embed connections".into(),
            ));
        }
    }
    Ok(())
}
fn first_party(app: &App, headers: &HeaderMap) -> std::result::Result<(), ApiError> {
    if let Some(origin) = headers.get("origin").and_then(|v| v.to_str().ok()) {
        let host = headers
            .get("host")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if origin != format!("https://{host}") && (app.secure || origin != format!("http://{host}"))
        {
            return Err(denied());
        }
    }
    Ok(())
}
/// [`first_party`] for the routes that create a challenge, a guest or a credential: a browser
/// always names the widget page's origin on these POSTs, so a request without one is a script
/// and is refused. Scripts can still name any origin; the per-address and per-agent caps bound
/// what they cost.
fn first_party_required(app: &App, headers: &HeaderMap) -> std::result::Result<(), ApiError> {
    if headers.get("origin").is_none() {
        return Err(denied());
    }
    first_party(app, headers)
}
pub(super) async fn challenge(
    State(app): State<App>,
    Path(id): Path<String>,
    peer: Option<Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Api {
    first_party_required(&app, &headers)?;
    let origin = required(&body, "origin", 256)?;
    let config = allowed(&app, &id, origin).await?;
    widget_serves(&app, &id).await?;
    let proof = required(&body, "code_challenge", 43)?;
    if proof.len() != 43
        || !proof
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(bad("S256 challenge required"));
    }
    let client = crate::account_authentication::throttle_client(&app, peer, &headers)?;
    rate(&app, &id, client, "challenge").await?;
    let challenge = uuid();
    let expires = now() + 300;
    app.store.put(&format!("embed:challenge:{challenge}"),&json!({"challenge_key":format!("embed:challenge:{challenge}"),"agent_id":id,"client":client.to_string(),"origin":origin,"revision":config["revision"],"proof":proof,"expires":expires})).await?;
    Ok(Json(json!({"challenge_id":challenge,"expires_at":expires})))
}
pub(super) async fn challenge_info(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    let doc = app
        .store
        .get(&format!("embed:challenge:{id}"))
        .await?
        .ok_or_else(denied)?;
    if doc["expires"].as_u64().unwrap_or(0) <= now() {
        return Err(denied());
    }
    let agent = doc["agent_id"].as_str().ok_or_else(denied)?;
    let user = identity["_user_id"].as_str().ok_or_else(denied)?;
    let config = allowed(&app, agent, doc["origin"].as_str().unwrap_or("")).await?;
    if config["revision"] != doc["revision"]
        || !(app.store.live_access(user, agent).await?.admitted()
            || invited_guest_may_connect(&app, agent, &config, user).await?)
    {
        return Err(denied());
    }
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM agents WHERE id=?")
        .bind(agent)
        .fetch_optional(&admin_agent_view(&app, agent).await?.store.agent_pool)
        .await
        .map_err(anyhow::Error::from)?;
    Ok(Json(
        json!({"agent":{"id":agent,"name":name},"origin":doc["origin"],"expires_at":doc["expires"]}),
    ))
}
pub(super) async fn authorize(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(body): Json<Value>,
) -> Api {
    let id = required(&body, "challenge_id", 36)?;
    let _guard = app.gate.lock().await;
    let mut doc = app
        .store
        .get(&format!("embed:challenge:{id}"))
        .await?
        .ok_or_else(denied)?;
    if doc["expires"].as_u64().unwrap_or(0) <= now() || !doc["user_id"].is_null() {
        return Err(denied());
    }
    let user = identity["_user_id"].as_str().ok_or_else(denied)?;
    let agent = doc["agent_id"].as_str().ok_or_else(denied)?;
    let config = allowed(&app, agent, doc["origin"].as_str().unwrap_or("")).await?;
    if config["revision"] != doc["revision"] {
        return Err(denied());
    }
    if !app.store.live_access(user, agent).await?.admitted() {
        if !invited_guest_may_connect(&app, agent, &config, user).await? {
            return Err(denied());
        }
        app.store
            .set_agent_membership(user, agent, access::Relationship::Caller, 0)
            .await?;
        if !app.store.live_access(user, agent).await?.admitted() {
            return Err(denied());
        }
    }
    doc["user_id"] = json!(user);
    doc["generation"] = identity["generation"].clone();
    doc["auth_key"] = identity["_auth_key"].clone();
    doc["auth_expires"] = identity["expires"].clone();
    // Redemption also needs this one-time code (only its digest is kept). The Connect popup
    // hands it only to the widget frame that opened it (`web/embed/auth-handoff.js`).
    let code = format!("{}{}", uuid(), uuid());
    doc["redeem_digest"] = json!(URL_SAFE_NO_PAD.encode(Sha256::digest(code.as_bytes())));
    app.store
        .put(&format!("embed:challenge:{id}"), &doc)
        .await?;
    Ok(Json(json!({"authorized":true,"redeem_code":code})))
}
async fn issue(app: &App, doc: &Value, account: &Value) -> Api {
    let user = account["user_id"].as_str().ok_or_else(denied)?;
    let agent = doc["agent_id"].as_str().ok_or_else(denied)?;
    let config = allowed(app, agent, doc["origin"].as_str().unwrap_or("")).await?;
    let access = app.store.live_access(user, agent).await?;
    if config["revision"] != doc["revision"] || !access.admitted() {
        return Err(denied());
    }
    if !widget_serves_for(app, &access).await {
        return Err(paused());
    }
    let principal = access::Principal::from_account(account)?;
    if principal.role == access::Role::Administrator {
        return Err(administrators_refused());
    }
    // `admitted` already refused a visitor of an agent that takes none; a guest an operator
    // raised above Visitor keeps the widget.
    if principal.role == access::Role::Guest
        && access.capability_level.id == "visitor"
        && !takes_visitors(app, agent, &config).await?
    {
        return Err(denied());
    }
    if !principal.active()
        || account["is_approved"] != true
        || !app
            .store
            .read_access_policy()
            .ok()
            .is_some_and(|p| registration::page_allowed(&p, "main", "chat", &principal))
    {
        return Err(denied());
    }
    // One for a website's pass has a letter in front, so each is looked up in one place.
    let by_pass = doc["pass"].is_object();
    let token = format!("{}{}{}", if by_pass { "p" } else { "" }, uuid(), uuid());
    let id = uuid();
    let expires = (now() + 3600).min(doc["auth_expires"].as_u64().unwrap_or(u64::MAX));
    let mut value = doc.clone();
    // The resume token itself is never stored in a credential record.
    if let Some(fields) = value.as_object_mut() {
        fields.remove("resume_token");
    }
    value["id"] = json!(id);
    value["expires"] = json!(expires);
    value["user_id"] = json!(user);
    value["generation"] = account["generation"].clone();
    let credential_key = credential_key(&token).ok_or_else(denied)?;
    value["credential_key"] = json!(credential_key);
    // After a pass nothing is kept to come back with: the page gives a new pass.
    let resume = if by_pass {
        client_pass::credential::keep(app, &credential_key, user, &value).await?;
        None
    } else {
        app.store.put(&credential_key, &value).await?;
        Some(keep_resume(app, doc, &value).await?)
    };
    // The descriptor drew a visitor's chat; anyone above that gets their own level's files.
    let viewer = Viewer::of(&access);
    let web_chat = if viewer.is_visitor() {
        Value::Null
    } else {
        widget_files(app, agent, &viewer).await?.1
    };
    let description = shown_description(app, agent, &web_chat).await?;
    // Whether the chat has the browser: nothing of it is loaded for anybody else.
    let browser = webagent_browser_relay::available(&app.store, user, agent)
        .await
        .unwrap_or(false);
    let mut answer = json!({"browser":browser,"web_chat":web_chat,"description":description,"token":token,"credential_id":id,"expires_at":expires,"user":{"user_id":user,"user":account["username"],"role":account["role"],"is_guest":principal.role==access::Role::Guest}});
    if let Some((token, expires)) = resume {
        answer["resume_token"] = json!(token);
        answer["resume_expires_at"] = json!(expires);
    }
    Ok(Json(answer))
}
/// Where the credential `token` is stored; `None` when it cannot be one.
fn credential_key(token: &str) -> Option<String> {
    let prefix = match token.len() {
        72 => "embed:credential:",
        73 if token.starts_with('p') => client_pass::credential::PREFIX,
        _ => return None,
    };
    Some(format!("{prefix}{}", digest(&json!(token))))
}
/// Live credentials one resume token keeps: one per open tab or page load within the hour;
/// issuing another removes the oldest, so browsing many pages does not fill the per-address cap.
const RESUME_CREDENTIALS: usize = 4;
/// Written into every stored connection by [`keep_resume`]. A signed-in one without it was
/// stored before Connect needed the popup's one-time code, and [`resume`] refuses it, so the
/// person connects again. Raising it ends every stored signed-in connection the same way:
/// every signed-in website visitor has to press Connect again, so never raise it casually.
const CONNECT_VERSION: u64 = 2;
/// Store (or renew) the visitor's resume token for this agent and website, with `credential`
/// just issued. `doc` carries the resume token being renewed (`resume_token`), if any. A token
/// lasts the agent's guest retention ([`guest_retention_days`]) from its last use; a signed-in
/// visitor's never outlives the sign-in it came from. Returns the token and its expiry.
async fn keep_resume(
    app: &App,
    doc: &Value,
    credential: &Value,
) -> std::result::Result<(String, u64), ApiError> {
    let token = match doc["resume_token"].as_str() {
        Some(token) => token.to_owned(),
        None => format!("{}{}", uuid(), uuid()),
    };
    let key = format!("embed:resume:{}", digest(&json!(token)));
    let agent = credential["agent_id"].as_str().ok_or_else(denied)?;
    let days = u64::from(guest_retention_days(app, agent).await?);
    let expires = (now() + days * 86_400).min(doc["auth_expires"].as_u64().unwrap_or(u64::MAX));
    let old = app.store.get(&key).await?;
    let mut credentials: Vec<Value> = old
        .as_ref()
        .and_then(|old| old["credentials"].as_array().cloned())
        .unwrap_or_default();
    credentials.push(credential["credential_key"].clone());
    while credentials.len() > RESUME_CREDENTIALS {
        if let Some(stale) = credentials.remove(0).as_str() {
            app.store.delete(stale).await?;
        }
    }
    let user = credential["user_id"].as_str().ok_or_else(denied)?;
    let record = json!({
        "agent_id": credential["agent_id"],
        "origin": credential["origin"],
        "user_id": user,
        "generation": credential["generation"],
        "auth_key": doc["auth_key"],
        "auth_expires": doc["auth_expires"],
        "credentials": credentials,
        "expires": expires,
        "connect": CONNECT_VERSION,
    });
    // Index row first (expiry and owner, no content), then the encrypted record.
    sqlx::query("INSERT INTO embed_resume(key,user_id,expires_at) VALUES(?,?,?) ON CONFLICT(key) DO UPDATE SET expires_at=excluded.expires_at")
        .bind(&key)
        .bind(user)
        .bind(i64::try_from(expires).unwrap_or(i64::MAX))
        .execute(&app.store.app_pool)
        .await
        .map_err(anyhow::Error::from)?;
    app.store.put(&key, &record).await?;
    Ok((token, expires))
}
/// Remove up to a batch of expired resume tokens (each a cheap indexed read); runs before each
/// resume, so the table holds only live tokens plus at most what one quiet day leaves.
async fn prune_resume(app: &App) -> anyhow::Result<()> {
    let expired: Vec<String> =
        sqlx::query_scalar("SELECT key FROM embed_resume WHERE expires_at<=? LIMIT 64")
            .bind(i64::try_from(now()).unwrap_or(i64::MAX))
            .fetch_all(&app.store.app_pool)
            .await?;
    for key in expired {
        app.store.delete(&key).await?;
        sqlx::query("DELETE FROM embed_resume WHERE key=?")
            .bind(&key)
            .execute(&app.store.app_pool)
            .await?;
    }
    Ok(())
}
/// Reconnect a returning visitor from the resume token their widget kept: the same guest (or
/// signed-in) account, its chats and history, without creating anything. Refused when the token
/// is unknown, expired, for another website, the account changed, or it is another agent's and
/// [`join_site_guest`] refuses it; the widget then starts fresh. Saving widget settings does not
/// end resume tokens, only live credentials.
pub(super) async fn resume(
    State(app): State<App>,
    Path(id): Path<String>,
    peer: Option<Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Api {
    first_party_required(&app, &headers)?;
    let origin = required(&body, "origin", 256)?;
    let token = required(&body, "resume_token", 72)?;
    if token.len() != 72 {
        return Err(unauthorized());
    }
    let config = allowed(&app, &id, origin).await?;
    widget_serves(&app, &id).await?;
    let client = crate::account_authentication::throttle_client(&app, peer, &headers)?;
    rate(&app, &id, client, "resume").await?;
    let _guard = app.gate.lock().await;
    prune_resume(&app).await?;
    let key = format!("embed:resume:{}", digest(&json!(token)));
    let doc = app.store.get(&key).await?.ok_or_else(unauthorized)?;
    if doc["origin"] != origin || doc["expires"].as_u64().unwrap_or(0) <= now() {
        return Err(unauthorized());
    }
    // A sign-in connected through an older Connect ([`CONNECT_VERSION`]); a guest has none.
    if doc["auth_key"].is_string() && doc["connect"] != CONNECT_VERSION {
        return Err(unauthorized());
    }
    let user = doc["user_id"].as_str().ok_or_else(unauthorized)?;
    let account = app
        .store
        .account_by_id(user)
        .await?
        .ok_or_else(unauthorized)?;
    if account["generation"] != doc["generation"] || !source_valid(&app, &doc).await {
        return Err(unauthorized());
    }
    if doc["agent_id"] != id.as_str() {
        join_site_guest(&app, &id, &config, &account).await?;
    }
    issue(
        &app,
        &json!({"agent_id":id,"origin":origin,"revision":config["revision"],"auth_key":doc["auth_key"],"auth_expires":doc["auth_expires"],"resume_token":token}),
        &account,
    )
    .await
}
/// One guest per website (`docs/guest-accounts.md`, "One guest per website"): the guest a
/// visitor already has on this website, from another agent's widget (the caller matched the
/// origin), chats with agent `id` too. Only a plain guest moves between agents; a sign-in stays
/// with the agent the visitor connected it to. A guest with no membership of `id` gets its visitor
/// membership as a new guest does, where `id` takes visitors in open mode; one who has a row
/// (raised, blocked, left or removed too) keeps it and [`issue`] decides. Nothing is created, so
/// no new-guest cap counts it, like an app guest opening another agent's chat.
async fn join_site_guest(
    app: &App,
    id: &str,
    config: &Value,
    account: &Value,
) -> std::result::Result<(), ApiError> {
    let user = account["user_id"].as_str().ok_or_else(unauthorized)?;
    if !plain_guest(app, account).await? {
        return Err(unauthorized());
    }
    if !has_membership(app, id, user).await? {
        // `blocked`: a guest of other accounts than this agent's.
        if !takes_visitors(app, id, config).await?
            || app.store.live_access(user, id).await?.blocked.is_some()
        {
            return Err(unauthorized());
        }
        app.store
            .set_agent_membership(user, id, access::Relationship::Caller, 0)
            .await?;
    }
    Ok(())
}
/// Whether `account` is a guest, no test account, while the app lets guests in.
async fn plain_guest(app: &App, account: &Value) -> std::result::Result<bool, ApiError> {
    let principal = access::Principal::from_account(account)?;
    Ok(principal.role == access::Role::Guest
        && !principal.test_account
        && registration::mode(app).await? == "public_registered")
}
/// Whether anything is recorded of `user` with agent `id`: raised, blocked, left or removed too.
async fn has_membership(app: &App, id: &str, user: &str) -> std::result::Result<bool, ApiError> {
    let scoped = admin_agent_view(app, id).await?;
    let repository = scoped.store.access_repository();
    Ok(repository.agent_membership(user, id).await?.is_some())
}
/// Whether Connect in the website chat of agent `id` makes `user` its visitor. An invitation makes
/// a guest who is in that chat only; they may go on under the rules of [`join_site_guest`]. This
/// changes nothing: the Connect window asks it first, and [`authorize`] gives the membership.
async fn invited_guest_may_connect(
    app: &App,
    id: &str,
    config: &Value,
    user: &str,
) -> std::result::Result<bool, ApiError> {
    let joined = app.store.shared_joined_by(user).await?;
    if !joined.iter().any(|(_, _, agent, _)| agent == id) {
        return Ok(false);
    }
    let account = app.store.account_by_id(user).await?.ok_or_else(denied)?;
    Ok(plain_guest(app, &account).await?
        && !has_membership(app, id, user).await?
        && takes_visitors(app, id, config).await?)
}
/// Wrong redemptions (verifier or one-time code) after which a Connect attempt ends.
const WRONG_REDEEMS_END: u64 = 3;

pub(super) async fn redeem(
    State(app): State<App>,
    peer: Option<Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Api {
    first_party_required(&app, &headers)?;
    let id = required(&body, "challenge_id", 36)?;
    let verifier = required(&body, "code_verifier", 128)?;
    if verifier.len() < 43
        || !verifier
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
    {
        return Err(denied());
    }
    let code = required(&body, "redeem_code", 72)?;
    let _guard = app.gate.lock().await;
    let key = format!("embed:challenge:{id}");
    let mut doc = app.store.get(&key).await?.ok_or_else(denied)?;
    if doc["expires"].as_u64().unwrap_or(0) <= now() {
        return Err(denied());
    }
    if doc["proof"] != URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
        || doc["redeem_digest"] != URL_SAFE_NO_PAD.encode(Sha256::digest(code.as_bytes()))
    {
        // A wrong verifier or code ends the attempt after a few tries: a retried or mistyped
        // request still gets another chance, guessing does not.
        let wrong = doc["wrong_redeems"].as_u64().unwrap_or(0) + 1;
        if wrong >= WRONG_REDEEMS_END {
            app.store.delete(&key).await?;
        } else {
            doc["wrong_redeems"] = json!(wrong);
            app.store.put(&key, &doc).await?;
        }
        return Err(denied());
    }
    let user = doc["user_id"].as_str().ok_or_else(denied)?;
    let account = app.store.account_by_id(user).await?.ok_or_else(denied)?;
    if account["generation"] != doc["generation"] || !source_valid(&app, &doc).await {
        return Err(denied());
    }
    let agent = doc["agent_id"].as_str().ok_or_else(denied)?;
    allowed(&app, agent, doc["origin"].as_str().unwrap_or("")).await?;
    let client = crate::account_authentication::throttle_client(&app, peer, &headers)?;
    rate(&app, agent, client, "redeem").await?;
    let result = issue(&app, &doc, &account).await?;
    app.store.delete(&key).await?;
    Ok(result)
}
pub(super) async fn guest(
    State(app): State<App>,
    Path(id): Path<String>,
    peer: Option<Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Api {
    first_party_required(&app, &headers)?;
    let origin = required(&body, "origin", 256)?;
    let _guard = app.gate.lock().await;
    let config = allowed(&app, &id, origin).await?;
    if !takes_visitors(&app, &id, &config).await?
        || registration::mode(&app).await? != "public_registered"
        || !app.store.has_admin_account().await?
    {
        return Err(denied());
    }
    // A paused widget creates no guest account.
    widget_serves(&app, &id).await?;
    let (client, via_edge) = crate::account_authentication::throttle_source(&app, peer, &headers)?;
    rate(&app, &id, client, "guest").await?;
    // The same admission as the app's guests: the agent's daily cap, then the app's
    // protections (per address group, per browser id the widget keeps, app-wide total),
    // counted and recorded in the guest creation log.
    let target = guest_target(&app, &id, false).await?.ok_or_else(denied)?;
    let limits = webagent_accounts::RequestLimits::from_policy(&app.store.read_access_policy()?)?;
    let browser = body["browser_id"]
        .as_str()
        .filter(|id| webagent_accounts::valid_browser_id(id));
    let attempt = webagent_accounts::guest_log::GuestAttempt {
        client,
        via_edge,
        browser,
        via: "widget",
        site: Some(origin),
        headers: &headers,
    };
    let group = GroupAccounts::open(&app.store, accounts_of(&app, &id).await?).await?;
    let accounts = group.repository();
    let entry = match accounts
        .admit_guest(&limits, &target, &attempt, now())
        .await?
    {
        Ok(entry) => entry,
        Err(refusal) => {
            let (status, message) = refusal.answer();
            return Err(ApiError(status, message.into()));
        }
    };
    let account = accounts
        .create_guest_account(crate::access::initial_guest_access())
        .await?;
    let user = account["user_id"].as_str().ok_or_else(denied)?;
    accounts.guest_entry_created(entry, user).await?;
    crate::guest_retention::guest_created(&app, user, now()).await?;
    // The agent's choice admits only a fresh guest as Caller. This does not change
    // account tiers, capability ceilings, tools, or agent ability permissions.
    app.store
        .set_agent_membership(user, &id, crate::access::Relationship::Caller, 0)
        .await?;
    let account = app.store.account_by_id(user).await?.ok_or_else(denied)?;
    issue(
        &app,
        &json!({"agent_id":id,"origin":origin,"revision":config["revision"]}),
        &account,
    )
    .await
}
/// Lets in the person a pass from the client's own server vouches for (docs/website-sign-in.md).
/// Every pass that is not accepted gets the same answer; why is in the owner's list.
pub(super) async fn identify(
    State(app): State<App>,
    Path(id): Path<String>,
    peer: Option<Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Api {
    use client_pass::identify::{Answer, Asked};
    first_party_required(&app, &headers)?;
    let origin = required(&body, "origin", 256)?;
    let config = allowed(&app, &id, origin).await?;
    // A pass is for the client's own websites; the app's pages have a sign-in of their own.
    if is_app_origin(origin, &webagent_webapp::pages::public_origin()) {
        return Err(denied());
    }
    widget_serves(&app, &id).await?;
    let client = crate::account_authentication::throttle_client(&app, peer, &headers)?;
    let guest = site_guest(&app, origin, body["guest_token"].as_str()).await?;
    let asked = Asked {
        agent: &id,
        group: accounts_of(&app, &id).await?,
        origin,
        client,
        pass: body["pass"].as_str().unwrap_or_default(),
        guest: guest
            .as_ref()
            .map(|(id, generation)| client_pass::identify::KnownGuest { id, generation }),
    };
    let arrived = match client_pass::identify::identify(&app, asked).await? {
        Answer::In(arrived) => arrived,
        Answer::Refused => {
            return Err(ApiError(
                StatusCode::FORBIDDEN,
                appcore_client_pass::REFUSED.into(),
            ))
        }
        Answer::TooMany => {
            return Err(ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "Try again in one minute".into(),
            ))
        }
    };
    let user = arrived.account["user_id"].as_str().ok_or_else(denied)?;
    if arrived.was_guest {
        forget_visitor(&app, user).await?;
    }
    // Before the level is read. At every pass: an earlier one may have been cut short, or the guest
    // had chatted with another agent of the group too.
    app.store.forget_guest_entry(user, &id).await?;
    let doc = json!({"agent_id":id,"origin":origin,"revision":config["revision"],
        "auth_expires":arrived.expires,"pass":arrived.vouched});
    let credential = issue(&app, &doc, &arrived.account).await?;
    // On the agent's People list at once, not from the first chat on: their name there is made up,
    // so the owner could not find them by it to block them. Changes no access.
    app.store.record_agent_visit(user, &id).await?;
    Ok(credential)
}
/// The guest whose own `token` this browser still has from the same website: ID and generation.
/// Anything else is no guest, and the person is let in without one.
async fn site_guest(
    app: &App,
    origin: &str,
    token: Option<&str>,
) -> anyhow::Result<Option<(String, String)>> {
    let Some(token) = token.filter(|token| token.len() == 72) else {
        return Ok(None);
    };
    let key = format!("embed:resume:{}", digest(&json!(token)));
    let Some(doc) = app.store.get(&key).await? else {
        return Ok(None);
    };
    // With `auth_key` it came from a sign-in in the app, not from a guest.
    let usable = doc["origin"] == origin
        && doc["expires"].as_u64().unwrap_or(0) > now()
        && doc["auth_key"].is_null();
    let text = |field: &str| doc[field].as_str().map(str::to_owned);
    Ok(text("user_id").zip(text("generation")).filter(|_| usable))
}
/// Ends the credential it is called with; the page removes what it shows and keeps.
pub(super) async fn sign_out(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    let key = identity["_auth_key"].as_str().ok_or_else(denied)?;
    if identity["_embed_agent"] != id.as_str() {
        return Err(denied());
    }
    if identity["pass"].is_object() {
        client_pass::credential::end(&app, key).await?;
    } else {
        app.store.delete(key).await?;
    }
    Ok(Json(json!({"signed_out":true})))
}
/// The group of accounts of agent `id`.
async fn accounts_of(
    app: &App,
    id: &str,
) -> std::result::Result<webagent_accounts::groups::AccountsId, ApiError> {
    app.store.accounts_id_of_agent(id).await?.ok_or_else(denied)
}
async fn source_valid(app: &App, doc: &Value) -> bool {
    match doc["auth_key"].as_str() {
        Some(key) => {
            let user = doc["user_id"].as_str().unwrap_or("admin");
            let live = async {
                let accounts = GroupAccounts::of_user(&app.store, user).await?;
                accounts
                    .repository()
                    .session_reference_live(key, user, &doc["generation"], now())
                    .await
            };
            live.await.unwrap_or(false)
        }
        None => true,
    }
}
pub(super) async fn revoke(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    let user = identity["_user_id"].as_str().ok_or_else(denied)?;
    for doc in app.store.list("embed:credential:").await? {
        if doc["id"] == id && doc["user_id"] == user {
            let key = doc["credential_key"].as_str().ok_or_else(denied)?;
            app.store.delete(key).await?;
            return Ok(Json(json!({"revoked":true})));
        }
    }
    Err(ApiError(
        StatusCode::NOT_FOUND,
        "Credential not found".into(),
    ))
}
/// Send owners their widget trial notices (7 days before the end, at the end), every minute
/// until the API stops. Each pass reads only the due `account_due` rows, never every account.
pub(crate) async fn widget_trial_service(app: App) {
    loop {
        tokio::select! {
            () = app.stop.cancelled() => break,
            () = tokio::time::sleep(WIDGET_TRIAL_TICK) => {}
        }
        if let Err(error) = widget_trial_notices(&app, now()).await {
            tracing::warn!(%error, "Widget trial notice pass failed");
        }
    }
}
/// One pass at `now`: each owner whose row is due is read again (tier, trial start) and gets
/// the notice now due, if any; the row then moves to the next notice or goes. A notice that
/// cannot be written, because the owner's record or own database cannot be read or does not open,
/// is tried again in an hour and holds up no other owner. Returns how many notices were sent.
pub(crate) async fn widget_trial_notices(app: &App, now: u64) -> anyhow::Result<usize> {
    let pool = &app.store.app_pool;
    let mut sent = 0;
    for owner in webagent_engine::due::passed(pool, WIDGET_TRIAL_DUE, now).await? {
        let tier = match app.store.listed_account(&owner).await? {
            ListedAccount::Unreadable => {
                // Later, so that it holds up no owner whose notice is due after it.
                let retry = Some(now.saturating_add(WIDGET_TRIAL_RETRY));
                webagent_engine::due::set(pool, &owner, WIDGET_TRIAL_DUE, retry).await?;
                continue;
            }
            ListedAccount::Whole(account) => {
                let tier_id = access::Principal::from_account(&account)?.tier_id;
                app.store.entitlement_tier(&tier_id).await.ok().flatten()
            }
            ListedAccount::Gone => None,
        };
        let limits = tier.map(|tier| tier.owner_limits).unwrap_or_default();
        let started = app
            .store
            .accounts_repository()
            .widget_trial_started(&owner)
            .await?;
        let (notice, mut next) = widget_trial::due_visit(&limits, started, now);
        if let (Some(notice), Some(started)) = (notice, started) {
            let ends = widget_trial::trial_end(started, limits.widget_trial_days.unwrap_or(0));
            let text = widget_trial_message(notice, ends);
            let written = async {
                let own = app.store.for_user(&owner).await?;
                let added = own.add_notice(notice.kind(), notice.severity(), &text);
                added.await
            };
            match written.await {
                Ok(()) => sent += 1,
                Err(error) => {
                    tracing::warn!(%error, "Widget trial notice not written; trying again later");
                    next = Some(now.saturating_add(WIDGET_TRIAL_RETRY));
                }
            }
        }
        webagent_engine::due::set(pool, &owner, WIDGET_TRIAL_DUE, next).await?;
    }
    Ok(sent)
}
/// The owner's notice text for `notice` of a trial that ends at `ends` (date in UTC).
fn widget_trial_message(notice: widget_trial::TrialNotice, ends: u64) -> String {
    let date = chrono::DateTime::from_timestamp(i64::try_from(ends).unwrap_or(i64::MAX), 0)
        .map(|at| at.format("%-d %B %Y").to_string())
        .unwrap_or_default();
    match notice {
        widget_trial::TrialNotice::Ending => format!(
            "Your website chat widget trial ends on {date} (UTC). After that your widgets pause; \
             their settings and visitor chats are kept, and a plan that includes widgets turns \
             them back on."
        ),
        widget_trial::TrialNotice::Ended => "Your website chat widget trial has ended and your \
             widgets are paused. Their settings and visitor chats are kept; a plan that \
             includes widgets turns them back on at once."
            .into(),
    }
}
// Also used by a long-lived stream; revocation must stop an already-open SSE.
pub(crate) async fn credential_valid(app: &App, doc: &Value) -> bool {
    let Some(key) = doc["credential_key"].as_str() else {
        return false;
    };
    if !app
        .store
        .get(key)
        .await
        .ok()
        .flatten()
        .is_some_and(|current| {
            current["id"] == doc["id"] && current["expires"].as_u64().unwrap_or(0) > now()
        })
    {
        return false;
    }
    let Some(agent) = doc["agent_id"].as_str() else {
        return false;
    };
    let Some(user) = doc["user_id"].as_str() else {
        return false;
    };
    if doc["expires"].as_u64().unwrap_or(0) <= now() || !source_valid(app, doc).await {
        return false;
    }
    if !doc["pass"].is_null() && !client_pass::credential::holds(app, key, &doc["pass"]).await {
        return false;
    }
    let config = allowed(app, agent, doc["origin"].as_str().unwrap_or(""))
        .await
        .ok();
    if !config.is_some_and(|c| c["revision"] == doc["revision"]) {
        return false;
    }
    let Some(account) = app.store.account_by_id(user).await.ok().flatten() else {
        return false;
    };
    let Ok(principal) = access::Principal::from_account(&account) else {
        return false;
    };
    principal.active()
        && account["is_approved"] == true
        && account["generation"] == doc["generation"]
        && (principal.role != access::Role::Guest
            || registration::mode(app).await.unwrap_or_default() == "public_registered")
        && match app.store.live_access(user, agent).await {
            Ok(access) if access.admitted() => widget_serves_for(app, &access).await,
            _ => false,
        }
        && app
            .store
            .read_access_policy()
            .ok()
            .is_some_and(|p| registration::page_allowed(&p, "main", "chat", &principal))
}
/// Widget credentials never carry administrator power (AUTH-9): one refusal for the whole class.
fn administrators_refused() -> ApiError {
    ApiError(
        StatusCode::FORBIDDEN,
        "Administrators use the app, not the embedded chat".into(),
    )
}
async fn bound_run_session(
    app: &App,
    actor: &str,
    agent: &str,
    id: &str,
    approval: bool,
) -> std::result::Result<Option<String>, ApiError> {
    let mut stores = vec![app.store.clone()];
    for entry in app.store.shared_sessions_for(actor).await? {
        if entry["agent_id"] != agent {
            continue;
        }
        if let Some(owner) = entry["owner_id"].as_str() {
            stores.push(app.store.for_user(owner).await?);
        }
    }
    for store in stores {
        let runs = if approval {
            store.runs_with_status(&["waiting_approval"]).await?
        } else {
            store.get(&key("run", id)).await?.into_iter().collect()
        };
        for run in runs {
            if approval && run["pending"]["id"] != id {
                continue;
            }
            let Some(sid) = run["session_id"].as_str() else {
                continue;
            };
            match crate::shared_chat::resolve(app, sid, actor).await {
                Ok(access) if access.agent_id == agent => return Ok(Some(sid.to_owned())),
                Err(error) if !crate::shared_chat::is_refusal(&error) => return Err(error.into()),
                _ => {}
            }
        }
    }
    Ok(None)
}
/// Refuses a session or message action on a website unless the app allows them there
/// (`website_actions` in the control catalogue) and the person's level holds a control for each.
async fn website_allows(
    app: &App,
    agent: &str,
    viewer: &Viewer,
    actions: &[Action],
) -> std::result::Result<(), ApiError> {
    let chat = crate::chat_config::chat(&app.store, agent).await?;
    if !chat.catalogue.website_actions {
        return Err(route_refused());
    }
    let held = chat.held(viewer);
    match actions.iter().find(|action| !held.allows(**action)) {
        Some(action) => Err(crate::chat_config::refused(*action)),
        None => Ok(()),
    }
}
/// The chat actions a website sign-in was once refused outright, checked against the person's
/// level before the ordinary route runs its own ownership checks.
async fn website_action(
    app: &App,
    request: &mut Request,
    parts: &[&str],
    access: &crate::shared_chat::SessionAccess,
) -> std::result::Result<(), ApiError> {
    let actions = match (request.method().as_str(), &parts[2..]) {
        ("POST", ["archive"]) => vec![Action::Archive],
        ("POST", ["unarchive"]) => vec![Action::Archive],
        ("POST", ["undo"]) => vec![Action::Undo],
        ("POST", ["fork"]) => vec![Action::Fork],
        ("POST", ["compact"]) => vec![Action::Context],
        ("POST", ["actions", _, "resolve"]) => vec![Action::Actions],
        ("POST", ["runs", _, "report"]) => vec![Action::Report],
        ("GET", ["tree"]) => vec![Action::SubAgents],
        ("PATCH", []) => {
            let bytes = axum::body::to_bytes(std::mem::take(request.body_mut()), 64 * 1024)
                .await
                .map_err(|_| bad("Invalid session change"))?;
            let change: Value =
                serde_json::from_slice(&bytes).map_err(|_| bad("Invalid session change"))?;
            if !change.is_object() {
                return Err(bad("Invalid session change"));
            }
            *request.body_mut() = axum::body::Body::from(bytes);
            [
                ("title", Action::Rename),
                ("pinned", Action::Pin),
                ("settled", Action::Dismiss),
                ("flag_dismissed", Action::Dismiss),
            ]
            .into_iter()
            .filter(|(field, _)| !change[*field].is_null())
            .map(|(_, action)| action)
            .collect()
        }
        _ => return Ok(()),
    };
    website_allows(app, &access.agent_id, &access.viewer, &actions).await
}
/// The answer to a failed [`crate::shared_chat::resolve`]: "refused" only when it refuses. The
/// page leaves a chat it is refused, and a busy or failing server says nothing about the chat.
fn chat_refused(error: anyhow::Error) -> ApiError {
    if crate::shared_chat::is_refusal(&error) {
        denied()
    } else {
        error.into()
    }
}
async fn scope_request(
    app: &App,
    doc: &Value,
    request: &mut Request,
) -> std::result::Result<(), ApiError> {
    let agent = doc["agent_id"].as_str().ok_or_else(denied)?;
    let path = request
        .uri()
        .path()
        .strip_prefix("/api/v3")
        .unwrap_or(request.uri().path())
        .to_owned();
    // The route itself was checked against the widget allowlist (`credential_routes`).
    // The only agent route on it is the panel's read of the bound agent's privacy mode.
    if path.starts_with("/agents/") && path != format!("/agents/{agent}/access-summary") {
        return Err(denied());
    }
    // The visitor's own Main Chat, with the bound agent only.
    if path.starts_with("/models/agents/")
        && path != format!("/models/agents/{agent}/main-chat/open")
        && path != format!("/models/agents/{agent}/main-notes")
    {
        return Err(denied());
    }
    // A widget's credential remains bound to one agent, even when the canonical
    // conversation lives in another participant's encrypted store.
    let actor = crate::shared_chat::actor(app);
    let parts: Vec<_> = path.trim_matches('/').split('/').collect();
    let session = if parts.first() == Some(&"sessions")
        && parts.len() > 1
        && !matches!(parts[1], "search" | "stats")
    {
        Some(parts[1].to_owned())
    } else if matches!(parts.first(), Some(&"runs") | Some(&"approvals")) && parts.len() > 1 {
        bound_run_session(app, actor, agent, parts[1], parts[0] == "approvals").await?
    } else {
        None
    };
    if matches!(parts.first(), Some(&"runs") | Some(&"approvals")) && session.is_none() {
        return Err(denied());
    }
    if let Some(id) = session {
        // Archive, un-archive and a settled-only mark act on an owned chat, including an archived one.
        let settled_only = if request.method() == axum::http::Method::PATCH
            && matches!(parts.as_slice(), ["sessions", _])
        {
            let body = std::mem::take(request.body_mut());
            let bytes = axum::body::to_bytes(body, 64 * 1024)
                .await
                .map_err(|_| bad("Invalid session change"))?;
            let change: Value =
                serde_json::from_slice(&bytes).map_err(|_| bad("Invalid session change"))?;
            *request.body_mut() = axum::body::Body::from(bytes);
            change.is_object()
                && change.get("settled").is_some_and(|value| !value.is_null())
                && ["title", "pinned", "flag_dismissed", "flag_run_id"]
                    .iter()
                    .all(|field| change.get(*field).is_none_or(Value::is_null))
        } else {
            false
        };
        let lifecycle = settled_only
            || (request.method() == axum::http::Method::POST
                && matches!(
                    parts.as_slice(),
                    ["sessions", _, "archive"] | ["sessions", _, "unarchive"]
                ));
        let resolved = if lifecycle {
            crate::shared_chat::resolve_lifecycle(app, &id, actor).await
        } else {
            crate::shared_chat::resolve(app, &id, actor).await
        };
        let access = match resolved {
            Ok(access) if access.agent_id == agent => access,
            Ok(_) => return Err(denied()),
            Err(error) => {
                // Another agent's chat is refused, also when that agent cannot be read any more.
                let chat = app.store.shared_directory(&id).await.ok().flatten();
                let others = chat.is_some_and(|chat| chat["agent_id"] != agent);
                return Err(if others {
                    denied()
                } else {
                    chat_refused(error)
                });
            }
        };
        website_action(app, request, &parts, &access).await?;
    } else if path.ends_with("/main-notes") {
        let live = app.store.live_access(actor, agent).await?;
        website_allows(app, agent, &Viewer::of(&live), &[Action::MainNotes]).await?;
    }
    if path == "/sessions" && request.method() == axum::http::Method::POST {
        let body = std::mem::take(request.body_mut());
        let bytes = axum::body::to_bytes(body, 2 * 1024 * 1024)
            .await
            .map_err(|_| bad("Invalid session request"))?;
        let mut value: Value =
            serde_json::from_slice(&bytes).map_err(|_| bad("Invalid session request"))?;
        if value.get("agent_id").is_some_and(|v| v != agent) {
            return Err(denied());
        }
        value["agent_id"] = json!(agent);
        *request.body_mut() =
            axum::body::Body::from(serde_json::to_vec(&value).map_err(anyhow::Error::from)?);
    }
    Ok(())
}
pub(crate) async fn bearer(app: &App, request: &mut Request) -> std::result::Result<(), ApiError> {
    first_party(app, request.headers())?;
    let token = request
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or_else(unauthorized)?;
    let auth_key = credential_key(token).ok_or_else(unauthorized)?;
    let mut doc = app.store.get(&auth_key).await?.ok_or_else(unauthorized)?;
    if !credential_valid(app, &doc).await {
        // A paused widget says so instead of asking the visitor to sign in again.
        if let Some(agent) = doc["agent_id"].as_str() {
            widget_serves(app, agent).await?;
        }
        return Err(unauthorized());
    }
    // Default deny: only the routes the embedded chat calls (credential_routes.rs).
    let matched = request
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .map(|matched| matched.as_str());
    if !super::credential_routes::widget_may(request.method(), matched) {
        return Err(route_refused());
    }
    let user = doc["user_id"].as_str().ok_or_else(unauthorized)?.to_owned();
    let mut caller = app.clone();
    caller.store = app.store.for_user(&user).await?;
    scope_request(&caller, &doc, request).await?;
    let account = app
        .store
        .account_by_id(&user)
        .await?
        .ok_or_else(unauthorized)?;
    // `credential_valid` checked this account active and approved during this request.
    let principal = access::Principal::from_account(&account).map_err(|_| unauthorized())?;
    if principal.role == access::Role::Administrator {
        return Err(administrators_refused());
    }
    let identity = Arc::new(access::identity::Identity {
        username: account["username"].as_str().unwrap_or_default().to_owned(),
        generation: account["generation"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        // Widget credentials are checked in full on every request.
        auth_epoch: None,
        kind: access::identity::CredentialKind::Widget,
        credential_key: auth_key.clone(),
        credential_record: Vec::new(),
        agent_id: doc["agent_id"].as_str().map(str::to_owned),
        principal,
    });
    doc["_auth_key"] = json!(auth_key);
    doc["_user_id"] = json!(user);
    doc["_role"] = json!(identity.effective_role());
    doc["_tier_id"] = account["tier_id"].clone();
    doc["_access_revision"] = account["access_revision"].clone();
    doc["_embed_agent"] = doc["agent_id"].clone();
    doc["_credential"] = json!(identity.kind.name());
    caller.identity = Some(identity.clone());
    request.extensions_mut().insert(caller);
    request.extensions_mut().insert(identity);
    request.extensions_mut().insert(doc);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::router;

    #[test]
    fn install_code_names_the_loader_and_the_agent() {
        let install = install("https://app.example/", "agent-1");
        assert_eq!(install["loader"], "https://app.example/web/embed/loader.js");
        assert_eq!(
            install["embed_code"],
            "<script src=\"https://app.example/web/embed/loader.js\" data-agent=\"agent-1\" async></script>"
        );
    }

    #[test]
    fn only_the_apps_own_origin_skips_the_widget_allow_list() {
        let public = "https://dev.webagent.live";
        assert!(is_app_origin("https://dev.webagent.live", public));
        assert!(is_app_origin(
            "https://dev.webagent.live",
            "https://dev.webagent.live/"
        ));
        assert!(!is_app_origin("https://evil.example", public));
        assert!(!is_app_origin(
            "https://dev.webagent.live.evil.example",
            public
        ));
        assert!(!is_app_origin("http://dev.webagent.live", public));
        assert!(!is_app_origin("", ""));
    }
    /// The headers a browser sends from the widget page: its own origin, first party.
    pub(super) fn widget_page() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("host", HeaderValue::from_static("dev.test"));
        headers.insert("origin", HeaderValue::from_static("https://dev.test"));
        headers
    }
    #[test]
    fn exact_origins_only() {
        assert!(origin_valid("https://example.com"));
        assert!(origin_valid("https://example.com:8443"));
        assert!(origin_valid("http://localhost:3000"));
        for value in [
            "https://example.com/",
            "https://example.com/path",
            "https://user@example.com",
            "https://example.com?x=1",
            "https://*.example.com",
            "https://example.com\n",
            "http://example.com",
            "null",
            "javascript:alert(1)",
        ] {
            assert!(!origin_valid(value), "{value}");
        }
    }
    /// The Connect popup is `/app` opened by the widget frame inside another site's page, and the
    /// handoff needs `window.opener`. Any Cross-Origin-Opener-Policy but `unsafe-none` on `/app`
    /// puts the popup in a new browsing context group and cuts the opener, so Connect breaks.
    #[tokio::test]
    async fn the_connect_popup_page_keeps_its_opener() {
        use tower::ServiceExt;
        let (_root, app) = crate::runtime_tests::fixture().await;
        for uri in ["/app?embed_auth=connect", "/app"] {
            let request = axum::http::Request::builder()
                .uri(uri)
                .body(axum::body::Body::empty())
                .unwrap();
            let response = crate::router(app.clone()).oneshot(request).await.unwrap();
            let policy = response
                .headers()
                .get("cross-origin-opener-policy")
                .map(|value| value.to_str().unwrap_or("").trim().to_ascii_lowercase());
            assert!(
                policy.as_deref().is_none_or(|policy| policy == "unsafe-none"),
                "{uri} sends Cross-Origin-Opener-Policy {policy:?}, which cuts the Connect popup's opener"
            );
        }
    }

    #[tokio::test]
    async fn wrong_redemptions_end_the_connect_attempt() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let member = widget_member(&app, "widget-wrong-codes").await;
        let generation =
            app.store.account_by_id(&member).await.unwrap().unwrap()["generation"].clone();
        let source_key = format!("auth:{}", digest(&json!(uuid())));
        let source = json!({"user_id":member,"generation":generation,"expires":now()+3600});
        app.store
            .put_account_doc(&source_key, &source)
            .await
            .unwrap();
        let identity = json!({"_user_id":member,"generation":generation,"_auth_key":source_key,"expires":now()+3600});
        let config = json!({"expected_revision":0,"config":{"enabled":true,"allowed_origins":["https://example.com"]}});
        config_put(
            State(app.clone()),
            Extension(json!({"_user_id":"admin"})),
            Path("shared_default".into()),
            Json(config),
        )
        .await
        .unwrap();
        let verifier = "fixture-verifier-abcdefghijklmnopqrstuvwxyz-0123456789";
        let proof = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let challenge = challenge(
            State(app.clone()),
            Path("shared_default".into()),
            None,
            widget_page(),
            Json(json!({"origin":"https://example.com","code_challenge":proof})),
        )
        .await
        .unwrap()
        .0;
        let id = challenge["challenge_id"].as_str().unwrap();
        let approved = authorize(
            State(app.clone()),
            Extension(identity),
            Json(json!({"challenge_id":id})),
        )
        .await
        .unwrap()
        .0;
        let code = approved["redeem_code"].as_str().unwrap().to_owned();
        let wrong = "w".repeat(72);
        let redeem_with = |redeem_code: String| {
            let app = app.clone();
            let body =
                json!({"challenge_id":id,"code_verifier":verifier,"redeem_code":redeem_code});
            async move { redeem(State(app), None, widget_page(), Json(body)).await }
        };
        for _ in 0..WRONG_REDEEMS_END {
            assert_eq!(
                redeem_with(wrong.clone()).await.unwrap_err().0,
                StatusCode::FORBIDDEN
            );
        }
        // The right code no longer works: the attempt ended.
        assert!(redeem_with(code).await.is_err());
        assert!(app
            .store
            .get(&format!("embed:challenge:{id}"))
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn pkce_credentials_scope_replay_and_live_revocation() {
        use axum::body::Body;
        use tower::ServiceExt;
        let (_root, app) = crate::runtime_tests::fixture().await;
        // Widgets are for ordinary accounts: the agent's administrator sets the widget up and a
        // member signs in to it.
        let member = widget_member(&app, "widget-member").await;
        let generation =
            app.store.account_by_id(&member).await.unwrap().unwrap()["generation"].clone();
        let source_key = format!("auth:{}", digest(&json!(uuid())));
        let source = json!({"user_id":member,"generation":generation,"expires":now()+3600});
        app.store
            .put_account_doc(&source_key, &source)
            .await
            .unwrap();
        let identity = json!({"_user_id":member,"generation":generation,"_auth_key":source_key,"expires":now()+3600});
        let admin = json!({"_user_id":"admin"});
        let config = json!({"expected_revision":0,"config":{"enabled":true,"allowed_origins":["https://example.com"]}});
        let _ = config_put(
            State(app.clone()),
            Extension(admin.clone()),
            Path("shared_default".into()),
            Json(config.clone()),
        )
        .await
        .unwrap();
        assert!(config_put(
            State(app.clone()),
            Extension(admin.clone()),
            Path("shared_default".into()),
            Json(config)
        )
        .await
        .is_err());
        assert!(allowed(&app, "shared_default", "https://evil.com")
            .await
            .is_err());
        let verifier = "fixture-verifier-abcdefghijklmnopqrstuvwxyz-0123456789";
        let challenge=challenge(State(app.clone()),Path("shared_default".into()),None, widget_page(),Json(json!({"origin":"https://example.com","code_challenge":URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))}))).await.unwrap().0;
        let id = challenge["challenge_id"].as_str().unwrap();
        assert!(redeem(
            State(app.clone()),
            None,
            widget_page(),
            Json(json!({"challenge_id":id,"code_verifier":verifier}))
        )
        .await
        .is_err());
        let review = challenge_info(
            State(app.clone()),
            Extension(identity.clone()),
            Path(id.into()),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(review["origin"], "https://example.com");
        assert_eq!(review["agent"]["id"], "shared_default");
        let approved = authorize(
            State(app.clone()),
            Extension(identity.clone()),
            Json(json!({"challenge_id":id})),
        )
        .await
        .unwrap()
        .0;
        let code = approved["redeem_code"].as_str().unwrap();
        assert_eq!(code.len(), 72);
        assert!(authorize(
            State(app.clone()),
            Extension(identity.clone()),
            Json(json!({"challenge_id":id}))
        )
        .await
        .is_err());
        assert!(redeem(State(app.clone()),None, widget_page(),Json(json!({"challenge_id":id,"code_verifier":"wrong-verifier-abcdefghijklmnopqrstuvwxyz-0123456789","redeem_code":code}))).await.is_err());
        // The verifier alone is not enough: redemption also needs the code the popup hands to
        // its widget frame, and a wrong one is refused.
        assert!(redeem(
            State(app.clone()),
            None,
            widget_page(),
            Json(json!({"challenge_id":id,"code_verifier":verifier}))
        )
        .await
        .is_err());
        let wrong = "w".repeat(72);
        let refused = redeem(
            State(app.clone()),
            None,
            widget_page(),
            Json(json!({"challenge_id":id,"code_verifier":verifier,"redeem_code":wrong})),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.0, StatusCode::FORBIDDEN);
        // One wrong code (a mistyped or retried request) leaves the attempt open.
        let credential = redeem(
            State(app.clone()),
            None,
            widget_page(),
            Json(json!({"challenge_id":id,"code_verifier":verifier,"redeem_code":code})),
        )
        .await
        .unwrap()
        .0;
        assert!(redeem(
            State(app.clone()),
            None,
            widget_page(),
            Json(json!({"challenge_id":id,"code_verifier":verifier,"redeem_code":code}))
        )
        .await
        .is_err());
        // The stored connection resumes. One stored before Connect needed the popup's code
        // (no `connect` mark) is refused, so the person connects again.
        let resume_token = credential["resume_token"].as_str().unwrap();
        let resume_as = || {
            resume(
                State(app.clone()),
                Path("shared_default".into()),
                None,
                widget_page(),
                Json(json!({"origin":"https://example.com","resume_token":resume_token})),
            )
        };
        assert_eq!(
            resume_as().await.unwrap().0["user"]["user_id"],
            member.as_str()
        );
        let stored = format!("embed:resume:{}", digest(&json!(resume_token)));
        let mut record = app.store.get(&stored).await.unwrap().unwrap();
        assert!(record["auth_key"].is_string());
        record.as_object_mut().unwrap().remove("connect");
        app.store.put(&stored, &record).await.unwrap();
        assert_eq!(resume_as().await.unwrap_err().0, StatusCode::UNAUTHORIZED);
        let token = credential["token"].as_str().unwrap();
        let request = |method: &str, path: &str, body: Value| {
            Request::builder()
                .method(method)
                .uri(path)
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap()
        };
        let response = router(app.clone())
            .oneshot(request(
                "POST",
                "/api/v3/sessions",
                json!({"client_request_id":"embed-create","agent_id":"shared_default"}),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let created: Value = serde_json::from_slice(&bytes).unwrap();
        let sid = created["id"].as_str().unwrap();
        assert_eq!(
            router(app.clone())
                .oneshot(request(
                    "GET",
                    &format!("/api/v3/sessions/{sid}"),
                    Value::Null
                ))
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        // The widget's tail and older-page reads go through the same route and rules as its
        // full read: the same rows, and a page of another history refused.
        let widget_read = |path: String| {
            let app = app.clone();
            let request = request("GET", &path, Value::Null);
            async move {
                let response = router(app).oneshot(request).await.unwrap();
                let status = response.status();
                let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
                    .await
                    .unwrap();
                (
                    status,
                    serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null),
                )
            }
        };
        let (_, widget_full) = widget_read(format!("/api/v3/sessions/{sid}")).await;
        let widget_revision = widget_full["session"]["history_revision"]
            .as_u64()
            .unwrap_or(0);
        let (status, widget_tail) = widget_read(format!("/api/v3/sessions/{sid}?tail=1")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(widget_tail["messages"], widget_full["messages"]);
        assert!(widget_tail["first_seq"].is_i64());
        let (status, widget_page) = widget_read(format!(
            "/api/v3/sessions/{sid}?before={}&history_revision={widget_revision}",
            widget_full["last_seq"].as_i64().unwrap_or(0) + 1
        ))
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(widget_page["messages"], widget_full["messages"]);
        let (status, _) = widget_read(format!(
            "/api/v3/sessions/{sid}?before=1&history_revision={}",
            widget_revision + 1
        ))
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(
            router(app.clone())
                .oneshot(request(
                    "POST",
                    "/api/v3/sessions",
                    json!({"client_request_id":"embed-wrong","agent_id":"another"})
                ))
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        for path in [
            "/api/v3/admin/access",
            "/api/v3/models/me/catalog",
            "/api/v3/sessions/missing",
            "/api/v3/sessions/missing/promotions",
        ] {
            assert_ne!(
                router(app.clone())
                    .oneshot(request("GET", path, Value::Null))
                    .await
                    .unwrap()
                    .status(),
                StatusCode::OK
            );
        }
        let member_store = app.store.for_user(&member).await.unwrap();
        member_store
            .put(
                "session:000-foreign",
                &json!({"id":"000-foreign","agent_id":"different","title":"Needle foreign"}),
            )
            .await
            .unwrap();
        member_store
            .put(
                "session:zzz-target",
                &json!({"id":"zzz-target","agent_id":"shared_default","title":"Needle target"}),
            )
            .await
            .unwrap();
        let response = router(app.clone())
            .oneshot(request(
                "GET",
                "/api/v3/sessions/search?q=needle&limit=1",
                Value::Null,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let found: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(found["results"].as_array().unwrap().len(), 1);
        assert_eq!(found["results"][0]["session_id"], "zzz-target");
        assert_eq!(
            router(app.clone())
                .oneshot(request("GET", "/api/v3/sessions/000-foreign", Value::Null))
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        let list = router(app.clone())
            .oneshot(request("GET", "/api/v3/sessions", Value::Null))
            .await
            .unwrap();
        let bytes = axum::body::to_bytes(list.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let list: Value = serde_json::from_slice(&bytes).unwrap();
        assert!(list["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["agent_id"] == "shared_default"));
        app.store.delete_account_doc(&source_key).await.unwrap();
        assert_eq!(
            router(app.clone())
                .oneshot(request(
                    "GET",
                    &format!("/api/v3/sessions/{sid}"),
                    Value::Null
                ))
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        app.store
            .put_account_doc(&source_key, &source)
            .await
            .unwrap();
        // A widget credential reaches no admin route.
        assert_eq!(
            router(app.clone())
                .oneshot(request("GET", "/api/v3/status", Value::Null))
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        // It may change the conversation's mode and model but no other setting, and only in a
        // conversation with its own agent (AUTH-9).
        for (method, path, body) in [
            (
                "PUT",
                "/api/v3/sessions/000-foreign/mode".to_owned(),
                json!({"mode":"auto"}),
            ),
            (
                "PUT",
                "/api/v3/sessions/000-foreign/model".to_owned(),
                json!({"entry_id":null,"expected_revision":0,"client_request_id":"foreign"}),
            ),
            (
                "PUT",
                format!("/api/v3/sessions/{sid}/abilities/web"),
                json!({"enabled":true}),
            ),
            (
                "POST",
                format!("/api/v3/sessions/{sid}/build-tasks/clear"),
                json!({}),
            ),
            (
                "POST",
                format!("/api/v3/sessions/{sid}/page-preview"),
                json!({"variant":"option-a"}),
            ),
        ] {
            assert_eq!(
                router(app.clone())
                    .oneshot(request(method, &path, body))
                    .await
                    .unwrap()
                    .status(),
                StatusCode::FORBIDDEN,
                "{method} {path}"
            );
        }
        assert_eq!(
            router(app.clone())
                .oneshot(request(
                    "GET",
                    &format!("/api/v3/sessions/{sid}/mode"),
                    Value::Null
                ))
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        let _ = config_put(State(app.clone()),Extension(admin.clone()),Path("shared_default".into()),Json(json!({"expected_revision":1,"config":{"enabled":false,"allowed_origins":["https://example.com"]}}))).await.unwrap();
        assert_eq!(
            router(app.clone())
                .oneshot(request(
                    "GET",
                    &format!("/api/v3/sessions/{sid}"),
                    Value::Null
                ))
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        // Issued credential can also be explicitly revoked by its owner.
        let _ = revoke(
            State(app.clone()),
            Extension(identity),
            Path(credential["credential_id"].as_str().unwrap().into()),
        )
        .await
        .unwrap();
    }
    /// An active ordinary account admitted to `shared_default` as a caller.
    async fn widget_member(app: &App, name: &str) -> String {
        let account = app
            .store
            .create_user_account(name, "fixture-long-password-hash")
            .await
            .unwrap();
        let id = account["user_id"].as_str().unwrap().to_owned();
        app.store
            .update_account_access(&id, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        app.store
            .set_agent_membership(
                &id,
                "shared_default",
                crate::access::Relationship::Caller,
                0,
            )
            .await
            .unwrap();
        id
    }
    #[tokio::test]
    async fn administrators_cannot_hold_widget_credentials() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let source_key = format!("auth:{}", digest(&json!(uuid())));
        app.store
            .put_account_doc(
                &source_key,
                &json!({"generation":"fixture-generation","expires":now()+3600}),
            )
            .await
            .unwrap();
        let admin = json!({"_user_id":"admin","generation":"fixture-generation","_auth_key":source_key,"expires":now()+3600});
        let _ = config_put(State(app.clone()),Extension(admin.clone()),Path("shared_default".into()),Json(json!({"expected_revision":0,"config":{"enabled":true,"allowed_origins":["https://example.com"]}}))).await.unwrap();
        let verifier = "fixture-verifier-abcdefghijklmnopqrstuvwxyz-0123456789";
        let challenge=challenge(State(app.clone()),Path("shared_default".into()),None, widget_page(),Json(json!({"origin":"https://example.com","code_challenge":URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))}))).await.unwrap().0;
        let id = challenge["challenge_id"].as_str().unwrap();
        // The administrator may approve the request, but no credential is ever issued.
        let approved = authorize(
            State(app.clone()),
            Extension(admin.clone()),
            Json(json!({"challenge_id":id})),
        )
        .await
        .unwrap()
        .0;
        let refused = redeem(
            State(app.clone()),
            None,
            widget_page(),
            Json(
                json!({"challenge_id":id,"code_verifier":verifier,"redeem_code":approved["redeem_code"]}),
            ),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.0, StatusCode::FORBIDDEN);
        assert_eq!(refused.1, administrators_refused().1);
        assert!(app
            .store
            .list("embed:credential:")
            .await
            .unwrap()
            .is_empty());
        // A credential that became an administrator's later is refused on its next request.
        let member = widget_member(&app, "promoted-member").await;
        let generation =
            app.store.account_by_id(&member).await.unwrap().unwrap()["generation"].clone();
        let token = format!("{}{}", uuid(), uuid());
        let credential_key = format!("embed:credential:{}", digest(&json!(token)));
        let config = allowed(&app, "shared_default", "https://example.com")
            .await
            .unwrap();
        app.store
            .put(
                &credential_key,
                &json!({"id":"c","credential_key":credential_key,"agent_id":"shared_default",
                    "origin":"https://example.com","revision":config["revision"],
                    "user_id":member,"generation":generation,"expires":now()+3600}),
            )
            .await
            .unwrap();
        let me = || {
            Request::builder()
                .uri("/api/v3/user/status")
                .header("authorization", format!("Bearer {token}"))
                .body(axum::body::Body::empty())
                .unwrap()
        };
        use tower::ServiceExt;
        assert_eq!(
            router(app.clone()).oneshot(me()).await.unwrap().status(),
            StatusCode::OK
        );
        app.store
            .update_account_access(
                &member,
                2,
                crate::access::AccountStatus::Active,
                crate::access::ADMINISTRATOR_TIER,
            )
            .await
            .unwrap();
        assert_eq!(
            router(app.clone()).oneshot(me()).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );
    }
    /// Somebody signed in to the chat on a website has the browser with that chat's agent. A
    /// visitor (no site is listed here), another agent, another website, an expired sign-in and an
    /// outside agent have not.
    #[tokio::test]
    async fn the_browser_opens_only_for_who_is_signed_in_with_the_chats_own_agent() {
        use tower::ServiceExt;
        use webagent_access_host_storage::CapabilityStore;
        const LIVE: &str = "/api/v3/browser/page/live";
        const ROUTES: [&str; 6] = ["hop", "rules", "socket", "work", "work/ack", "work/result"];
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        let _ = config_put(State(app.clone()),Extension(json!({"_user_id":"admin"})),Path("shared_default".into()),Json(json!({"expected_revision":0,"config":{"enabled":true,"allowed_origins":["https://example.com"]}}))).await.unwrap();
        let member = widget_member(&app, "browsing-member").await;
        let access = app
            .store
            .live_access(&member, "shared_default")
            .await
            .unwrap();
        let level_id = access.capability_level.id.clone();
        let switch = |on: bool| {
            let (app, level_id) = (app.clone(), level_id.clone());
            async move {
                let levels = app.store.capability_levels("shared_default").await.unwrap();
                let mut level = levels.levels[&level_id].clone();
                if on {
                    level.ability_exposure.insert(
                        "browser_control".into(),
                        crate::access::capabilities::Exposure::Loaded,
                    );
                } else {
                    level.ability_exposure.insert(
                        "browser_control".into(),
                        crate::access::capabilities::Exposure::Off,
                    );
                }
                app.store
                    .save_capability_level("shared_default", level, levels.revision)
                    .await
                    .unwrap();
            }
        };
        switch(true).await;
        let generation =
            app.store.account_by_id(&member).await.unwrap().unwrap()["generation"].clone();
        let revision = allowed(&app, "shared_default", "https://example.com")
            .await
            .unwrap()["revision"]
            .clone();
        let credential = |origin: &'static str, expires: u64| {
            let (app, member, generation, revision) = (
                app.clone(),
                member.clone(),
                generation.clone(),
                revision.clone(),
            );
            async move {
                let token = format!("{}{}", uuid(), uuid());
                let key = format!("embed:credential:{}", digest(&json!(token)));
                let doc = json!({"id":"c","credential_key":key,"agent_id":"shared_default",
                    "origin":origin,"revision":revision,"user_id":member,
                    "generation":generation,"expires":expires});
                app.store.put(&key, &doc).await.unwrap();
                token
            }
        };
        let call = |token: &str, method: &str, path: &str, agent: &str, body: Value| {
            let request = Request::builder()
                .method(method)
                .uri(format!("/api/v3/browser/page/{path}"))
                .header("authorization", format!("Bearer {token}"))
                .header("x-browser-agent", agent)
                .header("content-type", "application/json")
                .body(axum::body::Body::from(body.to_string()))
                .unwrap();
            let app = app.clone();
            async move {
                let response = router(app).oneshot(request).await.unwrap();
                let status = response.status();
                let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
                    .await
                    .unwrap();
                (
                    status,
                    serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null),
                )
            }
        };
        let signed_in = credential("https://example.com", now() + 3600).await;
        let own = "shared_default";
        let session = json!({"session":""});
        let (status, rules) = call(&signed_in, "POST", "rules", own, session.clone()).await;
        assert_eq!(status, StatusCode::OK, "{rules}");
        assert!(rules["sites"].is_array(), "{rules}");
        // A made-up engine file: past the gate and not there. A real one would be downloaded.
        let made_up = call(&signed_in, "GET", "engine/none", own, json!({})).await;
        assert_eq!(made_up.0, StatusCode::NOT_FOUND);

        let visitor = guest(
            State(app.clone()),
            Path("shared_default".into()),
            None,
            widget_page(),
            Json(json!({"origin":"https://example.com"})),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(visitor["browser"], false);
        let visitor = visitor["token"].as_str().unwrap().to_owned();
        let elsewhere = credential("https://other.example", now() + 3600).await;
        let expired = credential("https://example.com", now() - 1).await;
        // The shape of an outside agent's token, which only its own address takes.
        let outside = "x".repeat(72);
        for (who, token, agent, expected) in [
            ("visitor", &visitor, own, StatusCode::FORBIDDEN),
            (
                "other agent",
                &signed_in,
                "other-agent",
                StatusCode::FORBIDDEN,
            ),
            ("no agent", &signed_in, "", StatusCode::FORBIDDEN),
            ("other website", &elsewhere, own, StatusCode::UNAUTHORIZED),
            ("expired", &expired, own, StatusCode::UNAUTHORIZED),
            ("outside agent", &outside, own, StatusCode::UNAUTHORIZED),
        ] {
            for path in ROUTES {
                let body = json!({"session":"","page":"p","id":"i","url":"wss://site.example/"});
                let (status, answer) = call(token, "POST", path, agent, body).await;
                assert_eq!(status, expected, "{who} {path} {answer}");
            }
            // The engine's files name no agent; the sign-in's own one counts.
            if !matches!(who, "other agent" | "no agent") {
                let (status, _) = call(token, "GET", "engine/none", agent, json!({})).await;
                assert_eq!(status, expected, "{who} engine");
            }
        }

        // A live connection goes by a ticket for one use, without the sign-in in its address.
        let site = json!({"url":"wss://site.example/live","origin":"https://site.example"});
        let ticket = |token: String| {
            let asked = call(&token, "POST", "socket", own, site.clone());
            async move {
                let (status, answer) = asked.await;
                assert_eq!(status, StatusCode::OK, "{answer}");
                answer["ticket"].as_str().unwrap().to_owned()
            }
        };
        let connect = |path: &str, ticket: &str, origin: &str, cookie: &str| {
            let request = Request::get(format!("{path}?ticket={ticket}"))
                .header("host", "127.0.0.1:4567")
                .header("origin", origin)
                .header("cookie", cookie)
                .body(axum::body::Body::empty())
                .unwrap();
            let app = app.clone();
            async move { router(app).oneshot(request).await.unwrap().status() }
        };
        let page = "http://127.0.0.1:4567";
        let first = ticket(signed_in.clone()).await;
        assert_eq!(
            connect(LIVE, &first, "https://example.com", "").await,
            StatusCode::FORBIDDEN,
            "a page of the website itself"
        );
        // Past the gate: this request asks for no upgrade, so nothing is sent to the website.
        assert_eq!(
            connect(LIVE, &first, page, "").await,
            StatusCode::UPGRADE_REQUIRED
        );
        assert_eq!(connect(LIVE, &first, page, "").await, StatusCode::FORBIDDEN);
        assert_eq!(
            connect(LIVE, "made-up", page, "").await,
            StatusCode::FORBIDDEN
        );
        // The two ways in do not take each other's tickets, not even from the same person.
        let cookie = crate::runtime_tests::new_cookie();
        app.store
            .put_account_doc(
                &format!("auth:{}", digest(&json!(cookie))),
                &json!({"user_id":member,"generation":generation,"csrf":"c","expires":now()+3600}),
            )
            .await
            .unwrap();
        let cookie = format!("v3_session={cookie}");
        let app_path = "/api/v3/browser/page/socket";
        let widgets = ticket(signed_in.clone()).await;
        assert_eq!(
            connect(app_path, &widgets, page, &cookie).await,
            StatusCode::FORBIDDEN
        );
        let request = Request::post(app_path)
            .header("cookie", &cookie)
            .header("x-csrf-token", "c")
            .header("x-browser-agent", own)
            .header("content-type", "application/json")
            .body(axum::body::Body::from(site.to_string()))
            .unwrap();
        let response = router(app.clone()).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let apps: Value = serde_json::from_slice(&bytes).unwrap();
        let apps = apps["ticket"].as_str().unwrap();
        assert_eq!(connect(LIVE, apps, page, "").await, StatusCode::FORBIDDEN);

        // The owner takes Browser Control from this level: at once also for a ticket given before.
        let late = ticket(signed_in.clone()).await;
        switch(false).await;
        assert_eq!(connect(LIVE, &late, page, "").await, StatusCode::FORBIDDEN);
        let (status, _) = call(&signed_in, "POST", "rules", own, session).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    /// A website's visitor has the browser where the owner gave it to visitors and listed a site,
    /// and only with the chat's own agent on the chat's own website.
    #[tokio::test]
    async fn a_websites_visitor_browses_only_what_the_owner_listed() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        let _ = config_put(State(app.clone()),Extension(json!({"_user_id":"admin"})),Path("shared_default".into()),Json(json!({"expected_revision":0,"config":{"enabled":true,"allowed_origins":["https://example.com"]}}))).await.unwrap();
        crate::runtime_tests::grant_everywhere(&app, "browser_control").await;
        let list = |sites: &'static str| {
            let app = app.clone();
            async move {
                let store = app.store.for_agent("shared_default").await.unwrap();
                let mut saved = store.agent_abilities_for("shared_default").await.unwrap();
                let revision = saved["revision"].as_u64().unwrap();
                saved["settings"]["browser_control"] =
                    json!({"browser":"page","unrestricted":true,"allow_sites":sites});
                store.save_agent_abilities(&saved, revision).await.unwrap();
            }
        };
        let come = || async {
            let page = Json(json!({"origin":"https://example.com"}));
            let agent = Path("shared_default".into());
            guest(State(app.clone()), agent, None, widget_page(), page)
                .await
                .unwrap()
                .0
        };
        assert_eq!(come().await["browser"], false, "no site is listed");
        list("shop.invalid").await;
        let visitor = come().await;
        assert_eq!(visitor["browser"], true);
        let token = visitor["token"].as_str().unwrap().to_owned();
        let user = visitor["user"]["user_id"].as_str().unwrap().to_owned();
        let revision = allowed(&app, "shared_default", "https://example.com")
            .await
            .unwrap()["revision"]
            .clone();
        let generation = app.store.account_by_id(&user).await.unwrap().unwrap();
        let elsewhere = format!("{}{}", uuid(), uuid());
        let key = format!("embed:credential:{}", digest(&json!(elsewhere)));
        let doc = json!({"id":"c","credential_key":key,"agent_id":"shared_default",
            "origin":"https://other.example","revision":revision,"user_id":user,
            "generation":generation["generation"],"expires":now()+3600});
        app.store.put(&key, &doc).await.unwrap();
        let ask = |token: String, agent: &'static str, path: &'static str| {
            use tower::ServiceExt;
            let body = json!({"session":"","url":"wss://other.invalid/"});
            let request = Request::post(format!("/api/v3/browser/page/{path}"))
                .header("authorization", format!("Bearer {token}"))
                .header("x-browser-agent", agent)
                .header("content-type", "application/json")
                .body(axum::body::Body::from(body.to_string()))
                .unwrap();
            let app = app.clone();
            async move { router(app).oneshot(request).await.unwrap().status() }
        };
        let own = "shared_default";
        assert_eq!(ask(token.clone(), own, "rules").await, StatusCode::OK);
        let unlisted = ask(token.clone(), own, "socket").await;
        assert_eq!(unlisted, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            ask(token.clone(), "other-agent", "rules").await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(ask(elsewhere, own, "rules").await, StatusCode::UNAUTHORIZED);
        list("").await;
        assert_eq!(ask(token, own, "rules").await, StatusCode::FORBIDDEN);
    }
    /// A visitor's own chat has sharing as in the app: a link, the people's messages, removing
    /// somebody and answering the agent that asks for staff. A person who joined it has none of
    /// the owner's rights through a widget either, and another visitor nothing at all.
    #[tokio::test]
    async fn a_visitor_shares_their_chat_and_decides_who_is_in_it() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        crate::runtime_tests::set_sharing(
            &app,
            crate::shared_chat::SharedChatPolicy {
                shareable: true,
                help: true,
            },
        )
        .await;
        let configure = |revision: u64, enabled: bool| {
            config_put(
                State(app.clone()),
                Extension(json!({"_user_id":"admin"})),
                Path("shared_default".into()),
                Json(json!({"expected_revision":revision,
                    "config":{"enabled":enabled,"allowed_origins":["https://example.com"],
                        "return_pages":["https://example.com/chat"]}})),
            )
        };
        let _ = configure(0, true).await.unwrap();
        let sign_in = || async {
            guest(
                State(app.clone()),
                Path("shared_default".into()),
                None,
                widget_page(),
                Json(json!({"origin":"https://example.com"})),
            )
            .await
            .unwrap()
            .0
        };
        let (visitor, other) = (sign_in().await, sign_in().await);
        let visitor_id = visitor["user"]["user_id"].as_str().unwrap();
        let bearer = |signed: &Value| signed["token"].as_str().unwrap().to_owned();
        let (visitor_token, other_token) = (bearer(&visitor), bearer(&other));
        let new_chat = |request: &'static str| {
            let (app, token) = (app.clone(), visitor_token.clone());
            async move {
                let (status, made) = trial_call(
                    &app,
                    "POST",
                    "/api/v3/sessions",
                    ("bearer", &token),
                    json!({"client_request_id":request,"title":"Mine"}),
                )
                .await;
                assert_eq!(status, StatusCode::OK, "{made}");
                made["id"].as_str().unwrap().to_owned()
            }
        };
        let sid = new_chat("one").await;
        let chat = format!("/api/v3/sessions/{sid}");
        let of_visitor = |method: &'static str, tail: String, body: Value| {
            let (app, token, chat) = (app.clone(), visitor_token.clone(), chat.clone());
            async move {
                let url = format!("{chat}{tail}");
                trial_call(&app, method, &url, ("bearer", &token), body).await
            }
        };

        // The page tells the website what a finished run says only while nobody else is in the chat.
        let summary = || of_visitor("GET", "?view=summary".into(), Value::Null);
        assert_eq!(summary().await.1["others"], false);

        let request = json!({"client_request_id":"link"});
        let (status, link) = of_visitor("POST", "/invitations".into(), request).await;
        assert_eq!(status, StatusCode::OK, "{link}");
        let bob = widget_member(&app, "widget-bob").await;
        let bob_cookie = trial_sign_in(&app, &bob).await;
        let (status, joined) = trial_call(
            &app,
            "POST",
            "/api/v3/chat-invitations/redeem",
            ("cookie", &bob_cookie),
            json!({"token":link["token"],"client_request_id":"open"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{joined}");
        assert_eq!(
            joined["website"],
            json!({"origin":"https://example.com","page":"https://example.com/chat"})
        );
        assert_eq!(summary().await.1["others"], true);
        let (status, row) = trial_call(
            &app,
            "POST",
            &format!("{chat}/people-messages"),
            ("cookie", &bob_cookie),
            json!({"client_message_id":"hello","text":"Shall we take the blue one?"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{row}");
        let (status, page) = of_visitor("GET", "/people-messages".into(), Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(page.to_string().contains("the blue one"), "{page}");
        let read = json!({"seq":page["last_seq"]});
        let (status, read) = of_visitor("POST", "/people-messages/read".into(), read).await;
        assert_eq!((status, &read["unread"]), (StatusCode::OK, &json!(0)));

        let bob_token = trial_credential(&app, &bob, "shared_default").await;
        let out_of_it = format!("/people/{visitor_id}");
        let owners = [
            ("POST", "/invitations", json!({"client_request_id":"his"})),
            (
                "PUT",
                "/people-invite",
                json!({"allowed":true,"expected_revision":0}),
            ),
            (
                "POST",
                "/help/answer",
                json!({"request_id":"any","allow":true}),
            ),
            ("DELETE", out_of_it.as_str(), Value::Null),
        ];
        for (method, tail, body) in &owners {
            let url = format!("{chat}{tail}");
            let (status, refused) =
                trial_call(&app, method, &url, ("bearer", &bob_token), body.clone()).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {tail}");
            let text = refused["error"].as_str().unwrap_or_default();
            assert!(text.starts_with("Only the chat owner can"), "{refused}");
            let (status, _) =
                trial_call(&app, method, &url, ("bearer", &other_token), body.clone()).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {tail}");
        }
        let out = format!("/people/{bob}");
        let (status, removed) = of_visitor("DELETE", out, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{removed}");
        let (status, _) = trial_call(&app, "GET", &chat, ("bearer", &bob_token), Value::Null).await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        // Staff: in a private chat only after the visitor's yes, and never once sent away.
        let sam = widget_member(&app, "widget-sam").await;
        let member = app.store.agent_membership(&sam, "shared_default").await;
        let revision = member.unwrap().unwrap()["revision"].as_u64().unwrap();
        app.store
            .assign_agent_membership(
                "admin",
                &sam,
                "shared_default",
                crate::access::Relationship::Member,
                true,
                revision,
            )
            .await
            .unwrap();
        let sam_cookie = trial_sign_in(&app, &sam).await;
        let sam_joins = |sid: String| {
            let (app, cookie) = (app.clone(), sam_cookie.clone());
            async move {
                let url = format!("/api/v3/sessions/{sid}/join");
                trial_call(&app, "POST", &url, ("cookie", &cookie), json!({}))
                    .await
                    .0
            }
        };
        let mut owned = app.clone();
        owned.store = app.store.for_user(visitor_id).await.unwrap();
        let privacy = |sid: String, privacy: &'static str| {
            let store = owned.store.clone();
            async move {
                let key = format!("session:{sid}");
                let mut session = store.get(&key).await.unwrap().unwrap();
                session["conversation_privacy"] = json!(privacy);
                store.put(&key, &session).await.unwrap();
            }
        };
        privacy(sid.clone(), "private").await;
        let asks = crate::api::shared_staff::agent_asks;
        let asked = asks(&owned, &sid, visitor_id, "call", "run", "a refund").await;
        assert_eq!(asked.unwrap()["outcome"], "waiting_for_user");
        assert_eq!(sam_joins(sid.clone()).await, StatusCode::NOT_FOUND);
        let (_, sharing) = of_visitor("GET", "/sharing".into(), Value::Null).await;
        let yes = json!({"request_id":sharing["help"]["id"],"allow":true});
        let (status, answer) = of_visitor("POST", "/help/answer".into(), yes).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(sam_joins(sid.clone()).await, StatusCode::OK);
        let (_, page) = of_visitor("GET", "/people-messages".into(), Value::Null).await;
        assert!(page.to_string().contains("from the team joined."), "{page}");
        let out = format!("/people/{sam}");
        let (status, removed) = of_visitor("DELETE", out, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{removed}");
        assert_eq!(sam_joins(sid.clone()).await, StatusCode::NOT_FOUND);
        // One that may be reviewed they join as in the app, without being asked.
        let open = new_chat("two").await;
        privacy(open.clone(), "operator_reviewable").await;
        assert_eq!(sam_joins(open).await, StatusCode::OK);

        // Only somebody the website's chat would take hears of the way back, and only while it is on.
        let back = |user: String, origin: &'static str| {
            let app = app.clone();
            async move {
                website_return::page_for(&app, &user, "shared_default", origin)
                    .await
                    .unwrap()
            }
        };
        let site = "https://example.com";
        let page = Some("https://example.com/chat".to_owned());
        assert_eq!(back(visitor_id.into(), site).await, page);
        assert_eq!(back(visitor_id.into(), "https://other.example").await, None);
        assert_eq!(back("admin".into(), site).await, None);

        // The widget is switched off.
        let _ = configure(1, false).await.unwrap();
        assert_eq!(back(visitor_id.into(), site).await, None);
        let request = json!({"client_request_id":"late"});
        let (status, _) = of_visitor("POST", "/invitations".into(), request).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    /// A guest made by an invitation is in that chat only, until they press Connect on the website.
    #[tokio::test]
    async fn an_invited_guest_goes_on_at_the_website_as_the_same_guest() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        let sharing = crate::shared_chat::SharedChatPolicy {
            shareable: true,
            help: false,
        };
        // Takes visitors on websites only: its own Share link is off.
        crate::runtime_tests::admin_agent(&app, "site-agent").await;
        let visitors = |on: bool| {
            let app = app.clone();
            async move {
                let choice = json!({"visitor_access":on});
                crate::runtime_tests::set_member_access(&app, "site-agent", choice).await;
            }
        };
        visitors(true).await;
        crate::runtime_tests::set_sharing_of(&app, "site-agent", sharing).await;
        let site = "https://example.com";
        let _ = config_put(
            State(app.clone()),
            Extension(json!({"_user_id":"admin"})),
            Path("site-agent".into()),
            Json(json!({"expected_revision":0,"config":{"enabled":true,
                "allowed_origins":[site],"return_pages":["https://example.com/chat"]}})),
        )
        .await
        .unwrap();
        let body = Json(json!({"origin":site}));
        let agent = Path("site-agent".into());
        let visitor = guest(State(app.clone()), agent, None, widget_page(), body)
            .await
            .unwrap()
            .0;
        let bearer = ("bearer", visitor["token"].as_str().unwrap());
        let chat = json!({"client_request_id":"one","title":"Mine"});
        let (_, chat) = trial_call(&app, "POST", "/api/v3/sessions", bearer, chat).await;
        let url = format!(
            "/api/v3/sessions/{}/invitations",
            chat["id"].as_str().unwrap()
        );
        let request = json!({"client_request_id":"link"});
        let (status, link) = trial_call(&app, "POST", &url, bearer, request).await;
        assert_eq!(status, StatusCode::OK, "{link}");

        let new_guest = || async {
            let account = app.store.create_guest_account().await.unwrap();
            account["user_id"].as_str().unwrap().to_owned()
        };
        let connect = |user: String| {
            let app = app.clone();
            async move {
                let verifier = "fixture-verifier-abcdefghijklmnopqrstuvwxyz-0123456789";
                let proof = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
                let cookie = trial_sign_in(&app, &user).await;
                let ask = json!({"origin":site,"code_challenge":proof});
                let url = "/api/v3/embed/site-agent/challenge";
                let (_, asked) = trial_call(&app, "POST", url, ("", ""), ask).await;
                let id = json!({"challenge_id":asked["challenge_id"]});
                // The window's order: it reads what is asked first, which changes nothing.
                let store = app.store.for_agent("site-agent").await.unwrap();
                let row = || store.agent_membership(&user, "site-agent");
                let before = row().await.unwrap();
                let url = format!(
                    "/api/v3/embed/challenges/{}",
                    asked["challenge_id"].as_str().unwrap()
                );
                let (read, info) =
                    trial_call(&app, "GET", &url, ("cookie", &cookie), Value::Null).await;
                assert_eq!(row().await.unwrap(), before);
                if read == StatusCode::OK {
                    assert_eq!(
                        (&info["agent"]["id"], &info["origin"]),
                        (&json!("site-agent"), &json!(site))
                    );
                }
                let url = "/api/v3/embed/authorize";
                let (status, yes) = trial_call(&app, "POST", url, ("cookie", &cookie), id).await;
                assert_eq!(read, status, "the window and Connect agree");
                if status != StatusCode::OK {
                    return (status, yes);
                }
                let code = json!({"challenge_id":asked["challenge_id"],
                    "code_verifier":verifier,"redeem_code":yes["redeem_code"]});
                trial_call(&app, "POST", "/api/v3/embed/redeem", ("", ""), code).await
            }
        };
        let (ana, stranger) = (new_guest().await, new_guest().await);
        let cookie = trial_sign_in(&app, &ana).await;
        let open = json!({"token":link["token"],"client_request_id":"open"});
        let url = "/api/v3/chat-invitations/redeem";
        let (status, joined) = trial_call(&app, "POST", url, ("cookie", &cookie), open).await;
        assert_eq!(status, StatusCode::OK, "{joined}");
        assert_eq!(joined["website"]["page"], "https://example.com/chat");
        // Joining alone, or being some guest of the app, makes nobody a visitor of the agent.
        let member = |user: String| {
            let app = app.clone();
            async move {
                let store = app.store.for_agent("site-agent").await.unwrap();
                store.agent_membership(&user, "site-agent").await
            }
        };
        assert!(member(ana.clone()).await.unwrap().is_none());
        assert_eq!(connect(stranger.clone()).await.0, StatusCode::FORBIDDEN);
        assert!(member(stranger).await.unwrap().is_none());
        // A test account's guest hears of no way back: a website's chat never takes it.
        let tester = app
            .store
            .accounts_repository()
            .create_test_guest_account(access::initial_guest_access())
            .await
            .unwrap();
        let tester = tester["user_id"].as_str().unwrap();
        let page = website_return::page_for(&app, tester, "site-agent", site).await;
        assert_eq!(page.unwrap(), None);

        // Nor while the agent takes no visitors.
        visitors(false).await;
        let page = website_return::page_for(&app, &ana, "site-agent", site).await;
        assert_eq!(page.unwrap(), None);
        assert_eq!(connect(ana.clone()).await.0, StatusCode::FORBIDDEN);
        visitors(true).await;

        let (status, signed) = connect(ana.clone()).await;
        assert_eq!(status, StatusCode::OK, "{signed}");
        let user = &signed["user"];
        assert_eq!(
            (&user["user_id"], &user["is_guest"]),
            (&json!(ana), &json!(true))
        );
        let row = member(ana.clone()).await.unwrap().unwrap();
        assert_eq!(row["relationship"], "caller");

        // Once blocked they hear of no way back, and Connect refuses them.
        let revision = row["revision"].as_u64().unwrap();
        let blocked = crate::access::Relationship::Revoked;
        app.store
            .set_agent_membership(&ana, "site-agent", blocked, revision)
            .await
            .unwrap();
        let page = website_return::page_for(&app, &ana, "site-agent", site).await;
        assert_eq!(page.unwrap(), None);
        assert_eq!(connect(ana).await.0, StatusCode::FORBIDDEN);
    }
    /// A Plus account's widget keeps the widget's limits: no administrator routes, no settings
    /// changes, whatever the account's tier allows elsewhere.
    #[tokio::test]
    async fn a_plus_members_widget_keeps_widget_limits() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let source_key = format!("auth:{}", digest(&json!(uuid())));
        app.store
            .put_account_doc(
                &source_key,
                &json!({"generation":"fixture-generation","expires":now()+3600}),
            )
            .await
            .unwrap();
        let admin = json!({"_user_id":"admin","generation":"fixture-generation","_auth_key":source_key,"expires":now()+3600});
        let _ = config_put(State(app.clone()),Extension(admin),Path("shared_default".into()),Json(json!({"expected_revision":0,"config":{"enabled":true,"allowed_origins":["https://example.com"]}}))).await.unwrap();
        app.store
            .save_entitlement_tier(
                crate::access::Tier {
                    id: "plus".into(),
                    revision: 0,
                    model_policy: None,
                    max_sessions: 100,
                    max_active_runs: 25,
                    daily_turns: None,
                    owner_limits: Default::default(),
                },
                0,
            )
            .await
            .unwrap();
        let member = widget_member(&app, "plus-widget").await;
        app.store
            .update_account_access(&member, 2, crate::access::AccountStatus::Active, "plus")
            .await
            .unwrap();
        let generation =
            app.store.account_by_id(&member).await.unwrap().unwrap()["generation"].clone();
        let token = format!("{}{}", uuid(), uuid());
        let credential_key = format!("embed:credential:{}", digest(&json!(token)));
        let config = allowed(&app, "shared_default", "https://example.com")
            .await
            .unwrap();
        app.store
            .put(
                &credential_key,
                &json!({"id":"c","credential_key":credential_key,"agent_id":"shared_default",
                    "origin":"https://example.com","revision":config["revision"],
                    "user_id":member,"generation":generation,"expires":now()+3600}),
            )
            .await
            .unwrap();
        let send = |method: &str, uri: String| {
            Request::builder()
                .method(method)
                .uri(uri)
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(axum::body::Body::from("{}"))
                .unwrap()
        };
        use tower::ServiceExt;
        let status = |request: Request<axum::body::Body>| {
            let app = app.clone();
            async move { router(app).oneshot(request).await.unwrap().status() }
        };
        assert_eq!(
            status(send("GET", "/api/v3/user/status".into())).await,
            StatusCode::OK
        );
        for (method, uri) in [
            ("GET", "/api/v3/admin/access/accounts".to_owned()),
            ("GET", "/api/v3/status".to_owned()),
            (
                "GET",
                "/api/v3/models/catalog?agent_id=shared_default".to_owned(),
            ),
            (
                "PUT",
                "/api/v3/models/catalog?agent_id=shared_default".to_owned(),
            ),
        ] {
            assert_eq!(
                status(send(method, uri.clone())).await,
                StatusCode::FORBIDDEN,
                "{method} {uri}"
            );
        }
    }
    #[tokio::test]
    async fn a_disabled_widget_guest_is_refused_on_every_route() {
        use tower::ServiceExt;
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        let _ = config_put(State(app.clone()),Extension(json!({"_user_id":"admin"})),Path("shared_default".into()),Json(json!({"expected_revision":0,"config":{"enabled":true,"allowed_origins":["https://example.com"]}}))).await.unwrap();
        let issued = guest(
            State(app.clone()),
            Path("shared_default".into()),
            None,
            widget_page(),
            Json(json!({"origin":"https://example.com"})),
        )
        .await
        .unwrap()
        .0;
        let token = issued["token"].as_str().unwrap().to_owned();
        let user = issued["user"]["user_id"].as_str().unwrap().to_owned();
        let call = |path: &str| {
            Request::builder()
                .uri(path)
                .header("authorization", format!("Bearer {token}"))
                .body(axum::body::Body::empty())
                .unwrap()
        };
        let routes = ["/api/v3/sessions", "/api/v3/user/status"];
        for path in routes {
            assert_eq!(
                router(app.clone())
                    .oneshot(call(path))
                    .await
                    .unwrap()
                    .status(),
                StatusCode::OK,
                "{path}"
            );
        }
        let revision = app.store.account_by_id(&user).await.unwrap().unwrap()["access_revision"]
            .as_u64()
            .unwrap();
        app.store
            .update_account_access(
                &user,
                revision,
                crate::access::AccountStatus::Disabled,
                crate::access::ANONYMOUS_TIER,
            )
            .await
            .unwrap();
        for path in routes {
            assert_eq!(
                router(app.clone())
                    .oneshot(call(path))
                    .await
                    .unwrap()
                    .status(),
                StatusCode::UNAUTHORIZED,
                "{path}"
            );
        }
    }
    #[tokio::test]
    async fn unknown_credentials_return_authentication_failure() {
        use tower::ServiceExt;
        let (_root, app) = crate::runtime_tests::fixture().await;
        let request = Request::builder()
            .uri("/api/v3/sessions")
            .header("authorization", "Bearer unknown")
            .body(axum::body::Body::empty())
            .unwrap();
        assert_eq!(
            router(app).oneshot(request).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
    }
    #[tokio::test]
    async fn one_address_cannot_fill_the_agent_challenge_cap() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        for n in 0..CHALLENGES_PER_CLIENT {
            app.store
                .put(
                    &format!("embed:challenge:c{n}"),
                    &json!({"challenge_key":format!("embed:challenge:c{n}"),"agent_id":"agent-a",
                        "client":"192.0.2.7","expires":now() + 300}),
                )
                .await
                .unwrap();
        }
        let refused = rate(&app, "agent-a", "192.0.2.7".parse().unwrap(), "challenge").await;
        assert_eq!(refused.unwrap_err().0, StatusCode::TOO_MANY_REQUESTS);
        assert!(
            rate(&app, "agent-a", "192.0.2.8".parse().unwrap(), "challenge")
                .await
                .is_ok()
        );
    }
    #[tokio::test]
    async fn embed_throttle_preserves_password_login_budget() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        for _ in 0..30 {
            rate(&app, "agent-a", "192.0.2.1".parse().unwrap(), "challenge")
                .await
                .unwrap();
        }
        assert!(
            rate(&app, "agent-a", "192.0.2.1".parse().unwrap(), "challenge")
                .await
                .is_err()
        );
        assert!(
            rate(&app, "agent-b", "192.0.2.1".parse().unwrap(), "challenge")
                .await
                .is_ok()
        );
        assert!(
            rate(&app, "agent-a", "192.0.2.2".parse().unwrap(), "challenge")
                .await
                .is_ok()
        );
        assert!(rate(&app, "agent-a", "192.0.2.1".parse().unwrap(), "guest")
            .await
            .is_ok());
        assert!(app.login_attempts.is_empty().await);
    }
    #[tokio::test]
    async fn malformed_challenges_do_not_spend_valid_admission() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let _ = config_put(State(app.clone()), Extension(json!({"_user_id":"admin"})), Path("shared_default".into()),
            Json(json!({"expected_revision":0,"config":{"enabled":true,"allowed_origins":["https://example.com"]}}))).await.unwrap();
        for _ in 0..35 {
            assert!(challenge(
                State(app.clone()),
                Path("shared_default".into()),
                None,
                widget_page(),
                Json(json!({"origin":"https://example.com","code_challenge":"invalid"}))
            )
            .await
            .is_err());
        }
        assert!(challenge(
            State(app),
            Path("shared_default".into()),
            None,
            widget_page(),
            Json(json!({"origin":"https://example.com","code_challenge":"a".repeat(43)}))
        )
        .await
        .is_ok());
    }
    #[tokio::test]
    async fn guest_and_descriptor_fail_closed() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let identity = json!({"_user_id":"admin"});
        let _ = config_put(State(app.clone()),Extension(identity.clone()),Path("shared_default".into()),Json(json!({"expected_revision":0,"config":{"enabled":true,"allowed_origins":["https://example.com"]}}))).await.unwrap();
        assert!(guest(
            State(app.clone()),
            Path("shared_default".into()),
            None,
            widget_page(),
            Json(json!({"origin":"https://example.com"}))
        )
        .await
        .is_err());
        app.store.set_registration_policy("open").unwrap();
        crate::runtime_tests::set_member_access(
            &app,
            "shared_default",
            json!({"visitor_access":false}),
        )
        .await;
        assert!(guest(
            State(app.clone()),
            Path("shared_default".into()),
            None,
            widget_page(),
            Json(json!({"origin":"https://example.com"}))
        )
        .await
        .is_err());
        crate::runtime_tests::set_member_access(
            &app,
            "shared_default",
            json!({"visitor_access":true}),
        )
        .await;
        let issued = guest(
            State(app.clone()),
            Path("shared_default".into()),
            None,
            widget_page(),
            Json(json!({"origin":"https://example.com"})),
        )
        .await
        .unwrap()
        .0;
        // The public descriptor carries only the widget's presentation, resolved for the agent:
        // no chat_common, and so no execution mode, for an anonymous visitor.
        let mut allowed_args = HashMap::new();
        allowed_args.insert("origin".to_owned(), "https://example.com".to_owned());
        let answered = descriptor(
            State(app.clone()),
            Path("shared_default".into()),
            Query(allowed_args),
            HeaderMap::new(),
        )
        .await
        .unwrap();
        let bytes = axum::body::to_bytes(answered.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        let text = body.to_string();
        assert!(body.get("chat_common").is_none() && body.get("chat_ui").is_none());
        for hidden in ["chat_common", "execution_mode", "confirm_auto_mode"] {
            assert!(
                !text.contains(hidden),
                "the public descriptor leaks {hidden}"
            );
        }
        assert_eq!(body["agent"]["id"], "shared_default");
        assert!(body["agent"]["avatar_color"]
            .as_str()
            .is_some_and(|color| color.starts_with('#') && color.len() == 7));
        assert_eq!(body["agent"]["avatar_image"], "");
        assert!(body["widget"]["window"].is_object() && body["widget"]["launcher"].is_object());
        assert!(body["web_chat"]["chat-footer.json"].is_object());
        assert!(body["web_chat"].get("chat-widget.json").is_none());
        let credential_key = format!("embed:credential:{}", digest(&issued["token"]));
        let doc = app.store.get(&credential_key).await.unwrap().unwrap();
        assert!(credential_valid(&app, &doc).await);
        let membership = app
            .store
            .agent_membership(
                issued["user"]["user_id"].as_str().unwrap(),
                "shared_default",
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(membership["relationship"], "caller");
        assert_ne!(membership["agent_administrator"], true);
        app.store.set_registration_policy("restricted").unwrap();
        assert!(!credential_valid(&app, &doc).await);
        app.store.set_registration_policy("open").unwrap();
        assert!(credential_valid(&app, &doc).await);
        let _ = revoke(
            State(app.clone()),
            Extension(json!({"_user_id":issued["user"]["user_id"]})),
            Path(issued["credential_id"].as_str().unwrap().into()),
        )
        .await
        .unwrap();
        assert!(!credential_valid(&app, &doc).await);
        let mut args = HashMap::new();
        args.insert("origin".into(), "https://evil.com".into());
        assert!(descriptor(
            State(app.clone()),
            Path("shared_default".into()),
            Query(args),
            HeaderMap::new()
        )
        .await
        .is_err());
    }
    #[tokio::test]
    async fn widget_guests_resume_and_have_their_own_daily_caps() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        let admin = json!({"_user_id":"admin"});
        let config = |revision: u64| {
            json!({"expected_revision":revision,"config":{"enabled":true,"allowed_origins":["https://example.com","https://other.example"],
                "new_guests_per_day":2}})
        };
        let _ = config_put(
            State(app.clone()),
            Extension(admin.clone()),
            Path("shared_default".into()),
            Json(config(0)),
        )
        .await
        .unwrap();
        let new_guest = |headers: HeaderMap| {
            guest(
                State(app.clone()),
                Path("shared_default".into()),
                None,
                headers,
                Json(json!({"origin":"https://example.com"})),
            )
        };
        // A script that sends no Origin header gets no guest.
        let refused = new_guest(HeaderMap::new()).await.unwrap_err();
        assert_eq!(refused.0, StatusCode::FORBIDDEN);
        // The app's sign-up cap being used up does not stop guests.
        let mut used = 0;
        while crate::request_limits::new_account_admitted(&app).await {
            used += 1;
            assert!(used < 1000, "the daily new-account cap never filled");
        }
        let first = new_guest(widget_page()).await.unwrap().0;
        let token = first["resume_token"].as_str().unwrap().to_owned();
        assert_eq!(token.len(), 72);
        let _second = new_guest(widget_page()).await.unwrap();
        // The agent's own cap of two new guests a day is used, for its widget and its app
        // visitors alike, and a refused visitor gets no account.
        let accounts = || async {
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM user_accounts")
                .fetch_one(&app.store.accounts_pool)
                .await
                .unwrap()
        };
        let before = accounts().await;
        let refused = new_guest(widget_page()).await.unwrap_err();
        assert_eq!(refused.0, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(refused.1, "This agent is busy, try later");
        let refused = registration::guest_login(
            State(app.clone()),
            None,
            HeaderMap::new(),
            Json(json!({"agent":"shared_default"})),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.0, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(accounts().await, before);
        // Saving the settings ends live credentials but not resume tokens.
        let _ = config_put(
            State(app.clone()),
            Extension(admin),
            Path("shared_default".into()),
            Json(config(1)),
        )
        .await
        .unwrap();
        let resume_with = |origin: &str, token: &str, headers: HeaderMap| {
            resume(
                State(app.clone()),
                Path("shared_default".into()),
                None,
                headers,
                Json(json!({"origin":origin,"resume_token":token})),
            )
        };
        // Resuming creates nothing: the same guest and token, a new credential.
        let back = resume_with("https://example.com", &token, widget_page())
            .await
            .unwrap()
            .0;
        assert_eq!(back["user"]["user_id"], first["user"]["user_id"]);
        assert_eq!(back["resume_token"], first["resume_token"]);
        assert_ne!(back["token"], first["token"]);
        let credential = |issued: &Value| format!("embed:credential:{}", digest(&issued["token"]));
        let doc = app.store.get(&credential(&back)).await.unwrap().unwrap();
        assert!(credential_valid(&app, &doc).await);
        assert!(doc.get("resume_token").is_none());
        // Refused: no Origin header, another website, an unknown token.
        let refused = resume_with("https://example.com", &token, HeaderMap::new())
            .await
            .unwrap_err();
        assert_eq!(refused.0, StatusCode::FORBIDDEN);
        let refused = resume_with("https://other.example", &token, widget_page())
            .await
            .unwrap_err();
        assert_eq!(refused.0, StatusCode::UNAUTHORIZED);
        let refused = resume_with("https://example.com", &"x".repeat(72), widget_page())
            .await
            .unwrap_err();
        assert_eq!(refused.0, StatusCode::UNAUTHORIZED);
        // Many page loads keep only the newest credentials live.
        let mut issued = vec![back];
        for _ in 0..RESUME_CREDENTIALS {
            let next = resume_with("https://example.com", &token, widget_page())
                .await
                .unwrap()
                .0;
            issued.push(next);
        }
        assert!(app
            .store
            .get(&credential(&issued[0]))
            .await
            .unwrap()
            .is_none());
        let newest = app
            .store
            .get(&credential(&issued[RESUME_CREDENTIALS]))
            .await;
        assert!(newest.unwrap().is_some());
        // An expired token is refused, and the next resume prunes it.
        let key = format!("embed:resume:{}", digest(&json!(token)));
        let mut record = app.store.get(&key).await.unwrap().unwrap();
        record["expires"] = json!(0);
        app.store.put(&key, &record).await.unwrap();
        sqlx::query("UPDATE embed_resume SET expires_at=0")
            .execute(&app.store.app_pool)
            .await
            .unwrap();
        let refused = resume_with("https://example.com", &token, widget_page())
            .await
            .unwrap_err();
        assert_eq!(refused.0, StatusCode::UNAUTHORIZED);
        assert!(app.store.get(&key).await.unwrap().is_none());
    }
    /// Registered means no visitors through the widget, whichever way in and however long ago
    /// they came; people given more than Visitor and people with an account keep it.
    #[tokio::test]
    async fn registered_closes_every_widget_way_to_visitors_and_visitors_reopens_it() {
        use crate::runtime_tests::set_member_access;
        use tower::ServiceExt;
        const AGENT: &str = "shared_default";
        const SITE: &str = "https://example.com";
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        crate::runtime_tests::admin_agent(&app, "site-agent").await;
        // Old records: the login switch and the widget's own guest switch load and mean nothing.
        let choice = |visitors: bool| json!({"visitor_access":visitors,"app_login_members":false});
        for agent in [AGENT, "site-agent"] {
            set_member_access(&app, agent, choice(true)).await;
            let old = json!({"revision":1,"config":{"enabled":true,"guest_access":agent != AGENT,
                "allowed_origins":[SITE]}});
            let store = app.store.for_agent(agent).await.unwrap();
            store
                .put(&format!("agent:{agent}:embed"), &old)
                .await
                .unwrap();
        }
        let new_guest = |agent: &str| {
            guest(
                State(app.clone()),
                Path(agent.into()),
                None,
                widget_page(),
                Json(json!({"origin":SITE})),
            )
        };
        let resume_with = |agent: &str, token: &Value| {
            resume(
                State(app.clone()),
                Path(agent.into()),
                None,
                widget_page(),
                Json(json!({"origin":SITE,"resume_token":token})),
            )
        };
        let id_of = |issued: &Value| issued["user"]["user_id"].as_str().unwrap().to_owned();
        let live = |issued: &Value| {
            let app = app.clone();
            let key = format!("embed:credential:{}", digest(&issued["token"]));
            async move {
                let doc = app.store.get(&key).await.unwrap().unwrap();
                credential_valid(&app, &doc).await
            }
        };
        let status_with = |issued: &Value| {
            let app = app.clone();
            let bearer = format!("Bearer {}", issued["token"].as_str().unwrap());
            async move {
                let request = Request::builder()
                    .uri("/api/v3/sessions?status=active")
                    .header("authorization", bearer)
                    .body(axum::body::Body::empty())
                    .unwrap();
                router(app).oneshot(request).await.unwrap().status()
            }
        };
        let shown = || async {
            let args = HashMap::from([("origin".to_owned(), SITE.to_owned())]);
            let answer = descriptor(
                State(app.clone()),
                Path(AGENT.into()),
                Query(args),
                HeaderMap::new(),
            );
            let bytes = axum::body::to_bytes(answer.await.unwrap().into_body(), usize::MAX);
            serde_json::from_slice::<Value>(&bytes.await.unwrap()).unwrap()
        };
        let visitor = new_guest(AGENT).await.unwrap().0;
        let raised = new_guest(AGENT).await.unwrap().0;
        let blocked = new_guest(AGENT).await.unwrap().0;
        let elsewhere = new_guest("site-agent").await.unwrap().0;
        let never_joined = new_guest("site-agent").await.unwrap().0;
        let store = app.store.for_agent(AGENT).await.unwrap();
        for (issued, level, block) in [(&raised, Some("member"), false), (&blocked, None, true)] {
            store
                .access_repository()
                .manage_agent_member("admin", &id_of(issued), AGENT, level, block, 1)
                .await
                .unwrap();
        }
        let member = widget_member(&app, "site-regular").await;
        let admitted = |user: String| {
            let app = app.clone();
            async move {
                app.store
                    .live_access(&user, AGENT)
                    .await
                    .unwrap()
                    .admitted()
            }
        };
        let accounts = || async {
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM user_accounts")
                .fetch_one(&app.store.accounts_pool)
                .await
                .unwrap()
        };
        for open in [true, false, true] {
            set_member_access(&app, AGENT, choice(open)).await;
            let public = shown().await;
            assert_eq!(public["visitors"], open);
            assert_eq!(public["guest_notice"].is_null(), !open);
            assert!(public["config"].get("guest_access").is_none());
            // The connection already open, and every stream that asks it again.
            assert_eq!(live(&visitor).await, open);
            assert_eq!(status_with(&visitor).await == StatusCode::OK, open);
            assert_eq!(admitted(id_of(&visitor)).await, open);
            // The raised guest and the person with an account never notice; the blocked one stays out.
            assert!(live(&raised).await && admitted(id_of(&raised)).await);
            assert!(admitted(member.clone()).await);
            assert!(!live(&blocked).await && !admitted(id_of(&blocked)).await);
            // A new guest, a returning one and one from another agent on the same website.
            let before = accounts().await;
            let arrived = new_guest(AGENT).await;
            assert_eq!(arrived.is_ok(), open);
            assert_eq!(accounts().await, before + i64::from(open));
            let back = resume_with(AGENT, &visitor["resume_token"]).await;
            assert_eq!(back.is_ok(), open);
            if open {
                let joined = resume_with(AGENT, &elsewhere["resume_token"])
                    .await
                    .unwrap()
                    .0;
                assert_eq!(id_of(&joined), id_of(&elsewhere));
            } else {
                // One who joined while visitors were let in, and one who never did.
                let joined = resume_with(AGENT, &elsewhere["resume_token"]).await;
                assert_eq!(joined.unwrap_err().0, StatusCode::FORBIDDEN);
                let joining = resume_with(AGENT, &never_joined["resume_token"]).await;
                assert_eq!(joining.unwrap_err().0, StatusCode::UNAUTHORIZED);
                // Nothing about the earlier guest was removed.
                assert!(store
                    .agent_membership(&id_of(&visitor), AGENT)
                    .await
                    .unwrap()
                    .is_some_and(|row| row["relationship"] == "caller"));
            }
            assert!(resume_with(AGENT, &raised["resume_token"]).await.is_ok());
            assert!(resume_with(AGENT, &blocked["resume_token"]).await.is_err());
        }
    }
    /// The app's own site serves every agent's widget, one that is off too: there the share link
    /// decides about visitors, so its page is no way around that switch.
    #[tokio::test]
    async fn a_widget_that_is_off_takes_visitors_in_the_app_only_through_the_open_link() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        crate::runtime_tests::admin_agent(&app, "site-agent").await;
        let off = json!({"config":{"enabled":false}});
        let on = json!({"config":{"enabled":true}});
        for (visitors, link, by_link, by_widget) in [
            (true, false, false, true),
            (true, true, true, true),
            (false, true, false, false),
        ] {
            let value = json!({"visitor_access":visitors,"share_link":link});
            crate::runtime_tests::set_member_access(&app, "site-agent", value).await;
            assert_eq!(
                takes_visitors(&app, "site-agent", &off).await.unwrap(),
                by_link
            );
            assert_eq!(
                takes_visitors(&app, "site-agent", &on).await.unwrap(),
                by_widget
            );
        }
    }
    #[tokio::test]
    async fn one_guest_per_website_is_shared_by_its_agents() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        crate::runtime_tests::admin_agent(&app, "site-agent").await;
        crate::runtime_tests::set_member_access(&app, "site-agent", json!({"visitor_access":true}))
            .await;
        let admin = json!({"_user_id":"admin"});
        let both = json!(["https://example.com", "https://other.example"]);
        for agent in ["shared_default", "site-agent"] {
            let _ = config_put(
                State(app.clone()),
                Extension(admin.clone()),
                Path(agent.into()),
                Json(
                    json!({"expected_revision":0,"config":{"enabled":true,"allowed_origins":both}}),
                ),
            )
            .await
            .unwrap();
        }
        let new_guest = |agent: &str, origin: &str| {
            guest(
                State(app.clone()),
                Path(agent.into()),
                None,
                widget_page(),
                Json(json!({"origin":origin})),
            )
        };
        let resume_with = |agent: &str, origin: &str, token: &str| {
            resume(
                State(app.clone()),
                Path(agent.into()),
                None,
                widget_page(),
                Json(json!({"origin":origin,"resume_token":token})),
            )
        };
        let accounts = || async {
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM user_accounts")
                .fetch_one(&app.store.accounts_pool)
                .await
                .unwrap()
        };
        let first = new_guest("shared_default", "https://example.com")
            .await
            .unwrap()
            .0;
        let token = first["resume_token"].as_str().unwrap().to_owned();
        let user = first["user"]["user_id"].as_str().unwrap().to_owned();
        // Same website, another agent: the same guest, now its visitor too; nothing created.
        let before = accounts().await;
        let visitor = app.store.live_access(&user, "site-agent").await;
        assert!(!visitor.is_ok_and(|access| access.admitted()));
        let joined = resume_with("site-agent", "https://example.com", &token)
            .await
            .unwrap()
            .0;
        assert_eq!(joined["user"]["user_id"], user.as_str());
        assert_eq!(joined["resume_token"], token.as_str());
        assert_eq!(accounts().await, before);
        assert!(app
            .store
            .live_access(&user, "site-agent")
            .await
            .unwrap()
            .admitted());
        // And back to the first agent with the same token.
        let back = resume_with("shared_default", "https://example.com", &token)
            .await
            .unwrap()
            .0;
        assert_eq!(back["user"]["user_id"], user.as_str());
        // Another website never shares it: the token is refused there, and a guest made there
        // is a different one.
        let refused = resume_with("site-agent", "https://other.example", &token)
            .await
            .unwrap_err();
        assert_eq!(refused.0, StatusCode::UNAUTHORIZED);
        let other = new_guest("site-agent", "https://other.example")
            .await
            .unwrap()
            .0;
        assert_ne!(other["user"]["user_id"], user.as_str());
        // An agent that takes no visitors does not take the website's guest either.
        crate::runtime_tests::admin_agent(&app, "closed-agent").await;
        let _ = config_put(
            State(app.clone()),
            Extension(admin),
            Path("closed-agent".into()),
            Json(json!({"expected_revision":0,"config":{"enabled":true,"allowed_origins":both}})),
        )
        .await
        .unwrap();
        let refused = resume_with("closed-agent", "https://example.com", &token)
            .await
            .unwrap_err();
        assert_eq!(refused.0, StatusCode::UNAUTHORIZED);
        // A signed-in visitor's token stays with the agent it was connected to.
        let member = widget_member(&app, "site-member").await;
        let generation =
            app.store.account_by_id(&member).await.unwrap().unwrap()["generation"].clone();
        let signed_in = format!("{}{}", uuid(), uuid());
        app.store
            .put(
                &format!("embed:resume:{}", digest(&json!(signed_in))),
                &json!({"agent_id":"shared_default","origin":"https://example.com",
                    "user_id":member,"generation":generation,"credentials":[],
                    "expires":now()+3600}),
            )
            .await
            .unwrap();
        let refused = resume_with("site-agent", "https://example.com", &signed_in)
            .await
            .unwrap_err();
        assert_eq!(refused.0, StatusCode::UNAUTHORIZED);
    }
    #[tokio::test]
    async fn trigger_rules_validate_save_by_revision_and_reach_the_descriptor() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let admin = json!({"_user_id":"admin"});
        let _ = config_put(
            State(app.clone()),
            Extension(admin.clone()),
            Path("shared_default".into()),
            Json(json!({"expected_revision":0,"config":{"enabled":true,"allowed_origins":["https://example.com"]}})),
        )
        .await
        .unwrap();
        let put = |who: &Value, body: Value| {
            triggers_put(
                State(app.clone()),
                Extension(who.clone()),
                Path("shared_default".into()),
                Json(body),
            )
        };
        let rule = json!({"id":"cart-add","event":"cart_add","template":"Want the warranty for {{ name }}?",
            "fields":[{"name":"name"},{"name":"sku","max_length":12}],"lifetime":"days","days":3,
            "match":{"on":"datalayer","datalayer_event":"add_to_cart"}});
        let saved = put(&admin, json!({"expected_revision":0,"rules":[rule]}))
            .await
            .unwrap()
            .0;
        assert_eq!(saved["revision"], 1);
        assert_eq!(saved["rules"][0]["text"], "template");
        assert_eq!(saved["rules"][0]["match"]["datalayer_event"], "add_to_cart");
        // A stale revision is refused.
        let stale = put(&admin, json!({"expected_revision":0,"rules":[]}))
            .await
            .unwrap_err();
        assert_eq!(stale.0, StatusCode::CONFLICT);
        // Refused shapes: an undeclared placeholder, a mode (nothing is sent
        // without the visitor), days without a count,
        // duplicate ids, an unknown key, a bad event name.
        let base = |change: &dyn Fn(&mut Value)| {
            let mut rule = json!({"id":"r","event":"e","template":"Hi"});
            change(&mut rule);
            json!({"expected_revision":1,"rules":[rule]})
        };
        for body in [
            base(&|r| r["template"] = json!("Hi {{who}}")),
            base(&|r| r["mode"] = json!("auto_run")),
            base(&|r| r["lifetime"] = json!("days")),
            base(&|r| r["extra"] = json!(true)),
            base(&|r| r["event"] = json!("Cart Add")),
            base(&|r| r["match"] = json!({"on":"click"})),
            base(&|r| r["match"] = json!({"on":"load"})),
            base(&|r| r["match"] = json!({"on":"datalayer"})),
            base(&|r| r["match"] = json!({"on":"hover","selector":"a"})),
            base(&|r| r["match"] = json!({"on":"view","selector":"#x","seconds":601})),
            json!({"expected_revision":1,"rules":[{"id":"r","event":"e","template":"a"},{"id":"r","event":"f","template":"b"}]}),
        ] {
            let refused = put(&admin, body.clone()).await.unwrap_err();
            assert_eq!(refused.0, StatusCode::BAD_REQUEST, "{body}");
        }
        // Only the agent's managers may change them.
        let member = widget_member(&app, "trigger-member").await;
        let refused = put(
            &json!({"_user_id":member}),
            json!({"expected_revision":1,"rules":[]}),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.0, StatusCode::FORBIDDEN);
        // Saving rules leaves the widget settings (and so its live credentials) alone, and the
        // public descriptor carries the rules.
        assert_eq!(
            settings(&app, "shared_default").await.unwrap()["revision"],
            1
        );
        let mut args = HashMap::new();
        args.insert("origin".to_owned(), "https://example.com".to_owned());
        let answered = descriptor(
            State(app.clone()),
            Path("shared_default".into()),
            Query(args),
            HeaderMap::new(),
        )
        .await
        .unwrap();
        let bytes = axum::body::to_bytes(answered.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["triggers"]["revision"], 1);
        assert_eq!(body["triggers"]["rules"][0]["event"], "cart_add");
    }
    #[tokio::test]
    async fn descriptor_carries_welcome() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let admin = json!({"_user_id":"admin"});
        let agent = app.store.for_agent("shared_default").await.unwrap();
        let welcome = json!({"text":"Hi! I answer questions about orders.","starters":["Where is my order?"]});
        webagent_chat::agent_config::save(
            &agent.agent_pool,
            &agent,
            "shared_default",
            webagent_chat::agent_config::WELCOME_DOCUMENT,
            webagent_chat::agent_config::Change::Patch(&welcome),
            0,
            &json!({}),
            "admin",
            1,
        )
        .await
        .unwrap();
        let read = |origin: String| {
            let app = app.clone();
            async move {
                let mut args = HashMap::new();
                args.insert("origin".to_owned(), origin);
                let answered = descriptor(
                    State(app),
                    Path("shared_default".into()),
                    Query(args),
                    HeaderMap::new(),
                )
                .await
                .unwrap();
                let bytes = axum::body::to_bytes(answered.into_body(), usize::MAX)
                    .await
                    .unwrap();
                serde_json::from_slice::<Value>(&bytes).unwrap()
            }
        };
        // No enabled widget: even the app's own origin, which is always answered, gets no welcome.
        let app_origin = webagent_webapp::pages::public_origin();
        assert!(read(app_origin.clone()).await["welcome"].is_null());
        let _ = config_put(
            State(app.clone()),
            Extension(admin.clone()),
            Path("shared_default".into()),
            Json(json!({"expected_revision":0,"config":{"enabled":true,"allowed_origins":["https://example.com"]}})),
        )
        .await
        .unwrap();
        let body = read("https://example.com".into()).await;
        assert_eq!(
            body["welcome"]["text"],
            "Hi! I answer questions about orders."
        );
        assert_eq!(body["welcome"]["starters"][0], "Where is my order?");
        // The agent's description is public only once the widget's header shows it.
        sqlx::query("UPDATE agents SET description=? WHERE id='shared_default'")
            .bind("Answers about orders.\nInternal: ask Kim.")
            .execute(&agent.agent_pool)
            .await
            .unwrap();
        let before = read("https://example.com".into()).await;
        assert!(before["agent"]["description"].is_null());
        assert!(!before.to_string().contains("Answers about orders."));
        let header = json!({"header":{"widget":{"rows":[{"left":["agent-details"],"center":[],"right":[]}]}}});
        let change = json!({"patch":header,"expected_revision":0});
        let _ = crate::chat_config::patch(
            Extension(app.clone()),
            Path(("shared_default".into(), "web".into())),
            Json(serde_json::from_value(change).unwrap()),
        )
        .await
        .map_err(|error| error.1)
        .unwrap();
        let after = read("https://example.com".into()).await;
        assert_eq!(after["agent"]["description"], "Answers about orders.");
        assert!(!after.to_string().contains("ask Kim"));
    }
    /// PERSONAL-REACH: on the app's own pages page-trigger rules come only from agents an
    /// administrator owns, since they would watch the person's other chats and pages there;
    /// another owner's rules still reach that owner's own allowed sites.
    #[tokio::test]
    async fn trigger_rules_reach_the_apps_own_pages_only_from_administrators_agents() {
        use crate::plus_tier_moved_tests::{add_tier, member, owned_agent};
        let (_root, app) = crate::runtime_tests::fixture().await;
        add_tier(&app, "plus").await;
        let bob = member(&app, "trigger-owner", "plus").await;
        let bobs = owned_agent(&app, &bob).await;
        let rule = json!({"id":"chat-text","event":"chat_text","template":"{{ text }}",
            "fields":[{"name":"text","max_length":500}],
            "match":{"on":"view","selector":"#chat-panel .bubble","seconds":0}});
        for (who, agent) in [("admin", "shared_default"), (bob.as_str(), bobs.as_str())] {
            let _ = config_put(
                State(app.clone()),
                Extension(json!({"_user_id":who})),
                Path(agent.into()),
                Json(json!({"expected_revision":0,"config":{"enabled":true,
                    "allowed_origins":["https://shop.example"]}})),
            )
            .await
            .unwrap();
            triggers_put(
                State(app.clone()),
                Extension(json!({"_user_id":who})),
                Path(agent.into()),
                Json(json!({"expected_revision":0,"rules":[rule]})),
            )
            .await
            .unwrap();
        }
        let rules = |agent: &str, origin: String| {
            let (app, agent) = (app.clone(), agent.to_owned());
            async move {
                let mut args = HashMap::new();
                args.insert("origin".to_owned(), origin);
                let answered = descriptor(State(app), Path(agent), Query(args), HeaderMap::new())
                    .await
                    .unwrap();
                let bytes = axum::body::to_bytes(answered.into_body(), usize::MAX)
                    .await
                    .unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                body["triggers"]["rules"].as_array().unwrap().len()
            }
        };
        let own_pages = webagent_webapp::pages::public_origin();
        assert_eq!(rules("shared_default", own_pages.clone()).await, 1);
        assert_eq!(rules(&bobs, own_pages).await, 0);
        assert_eq!(rules(&bobs, "https://shop.example".into()).await, 1);
    }
    /// One request with a sign-in cookie or a widget bearer; returns the status and JSON body.
    async fn trial_call(
        app: &App,
        method: &str,
        uri: &str,
        auth: (&str, &str),
        body: Value,
    ) -> (StatusCode, Value) {
        use tower::ServiceExt;
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json");
        request = match auth {
            ("cookie", token) => request
                .header("cookie", format!("v3_session={token}"))
                .header("x-csrf-token", "fixture-csrf"),
            ("bearer", token) => request.header("authorization", format!("Bearer {token}")),
            // A public POST comes from the widget page, which a browser names as its origin.
            _ if method == "POST" => request
                .header("host", "dev.test")
                .header("origin", "https://dev.test"),
            _ => request,
        };
        let response = router(app.clone())
            .oneshot(
                request
                    .body(axum::body::Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn trial_sign_in(app: &App, user: &str) -> String {
        let token = crate::runtime_tests::new_cookie();
        let record = app.store.account_by_id(user).await.unwrap().unwrap();
        app.store
            .put_account_doc(
                &format!("auth:{}", digest(&json!(token))),
                &json!({"id":uuid(),"user_id":user,"csrf":"fixture-csrf",
                    "generation":record["generation"],"expires":now()+3600}),
            )
            .await
            .unwrap();
        token
    }

    /// A widget credential of `visitor` on `agent` for https://example.com; returns its token.
    async fn trial_credential(app: &App, visitor: &str, agent: &str) -> String {
        let generation =
            app.store.account_by_id(visitor).await.unwrap().unwrap()["generation"].clone();
        let config = settings(app, agent).await.unwrap();
        let token = format!("{}{}", uuid(), uuid());
        let credential_key = format!("embed:credential:{}", digest(&json!(token)));
        app.store
            .put(
                &credential_key,
                &json!({"id":uuid(),"credential_key":credential_key,"agent_id":agent,
                    "origin":"https://example.com","revision":config["revision"],
                    "user_id":visitor,"generation":generation,"expires":now()+3600}),
            )
            .await
            .unwrap();
        token
    }

    /// A fresh widget credential of `visitor` on `agent` asks `/user/status` (the embedded
    /// chat's own refresh): status and body.
    async fn trial_me(app: &App, visitor: &str, agent: &str) -> (StatusCode, Value) {
        let token = trial_credential(app, visitor, agent).await;
        trial_call(
            app,
            "GET",
            "/api/v3/user/status",
            ("bearer", &token),
            Value::Null,
        )
        .await
    }

    /// Issues `visitor` a widget credential on `agent` at the current configuration revision.
    async fn trial_issue(app: &App, visitor: &str, agent: &str) -> Api {
        let config = settings(app, agent).await.unwrap();
        let account = app.store.account_by_id(visitor).await.unwrap().unwrap();
        let doc =
            json!({"agent_id":agent,"origin":"https://example.com","revision":config["revision"]});
        issue(app, &doc, &account).await
    }

    /// Moves the owner's recorded trial start (test only: the app writes it once).
    async fn set_trial_start(app: &App, owner: &str, at: u64) {
        sqlx::query("UPDATE user_accounts SET widget_trial_started=? WHERE user_id=?")
            .bind(i64::try_from(at).unwrap())
            .bind(owner)
            .execute(&app.store.accounts_pool)
            .await
            .unwrap();
    }

    async fn trial_due(app: &App, owner: &str) -> Option<u64> {
        webagent_engine::due::all(&app.store.app_pool)
            .await
            .unwrap()
            .into_iter()
            .find(|(user, kind, _)| user == owner && kind == WIDGET_TRIAL_DUE)
            .map(|(_, _, at)| at)
    }

    /// The notice of an owner whose account cannot be read waits; the next owner's turn comes.
    #[tokio::test]
    async fn an_unreadable_owner_holds_up_no_other_trial_notice() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let broken = widget_member(&app, "broken-owner").await;
        let whole = widget_member(&app, "whole-owner").await;
        // This one opens, but its level is none (#999).
        let odd = widget_member(&app, "odd-owner").await;
        let record: Vec<u8> = sqlx::query_scalar("SELECT value FROM user_accounts WHERE user_id=?")
            .bind(&odd)
            .fetch_one(&app.store.accounts_pool)
            .await
            .unwrap();
        let mut record = app.store.unseal_account(&record).unwrap();
        record["tier_id"] = json!("");
        sqlx::query("UPDATE user_accounts SET value=? WHERE user_id=?")
            .bind(app.store.seal_account(&record).unwrap())
            .bind(&odd)
            .execute(&app.store.accounts_pool)
            .await
            .unwrap();
        for (owner, at) in [(&broken, 1_000), (&odd, 1_000), (&whole, 1_001)] {
            let pool = &app.store.app_pool;
            webagent_engine::due::set(pool, owner, WIDGET_TRIAL_DUE, Some(at))
                .await
                .unwrap();
        }
        sqlx::query("UPDATE user_accounts SET value=zeroblob(8) WHERE user_id=?")
            .bind(&broken)
            .execute(&app.store.accounts_pool)
            .await
            .unwrap();
        widget_trial_notices(&app, 2_000).await.unwrap();
        let retry = Some(2_000 + WIDGET_TRIAL_RETRY);
        assert_eq!(trial_due(&app, &broken).await, retry);
        assert_eq!(trial_due(&app, &odd).await, retry);
        // No trial started, so nothing is left to tell.
        assert_eq!(trial_due(&app, &whole).await, None);
    }

    /// An owner's own database that does not open holds up no other owner's notice (#1058).
    #[tokio::test]
    async fn a_database_that_does_not_open_holds_up_no_other_trial_notice() {
        const NOW: u64 = 40 * 86_400;
        let (root, app) = crate::runtime_tests::fixture().await;
        let mut free = app.store.entitlement_tier("free").await.unwrap().unwrap();
        let revision = free.revision;
        free.owner_limits.widgets = Some(Widgets::Trial);
        free.owner_limits.widget_trial_days = Some(30);
        app.store
            .save_entitlement_tier(free, revision)
            .await
            .unwrap();
        let shut = widget_member(&app, "shut-owner").await;
        let next = widget_member(&app, "next-owner").await;
        for (owner, at) in [(&shut, 1_000), (&next, 1_001)] {
            set_trial_start(&app, owner, 1).await;
            webagent_engine::due::set(&app.store.app_pool, owner, WIDGET_TRIAL_DUE, Some(at))
                .await
                .unwrap();
        }
        app.store.user_states.write().await.remove(&shut);
        let folder = root.path().join("user_data").join(&shut);
        let _ = std::fs::remove_dir_all(&folder);
        // A folder where the file belongs: it opens as no database.
        std::fs::create_dir_all(folder.join(format!("{shut}.db"))).unwrap();
        assert!(app.store.for_user(&shut).await.is_err());
        assert_eq!(widget_trial_notices(&app, NOW).await.unwrap(), 1);
        let retry = Some(NOW + WIDGET_TRIAL_RETRY);
        assert_eq!(trial_due(&app, &shut).await, retry);
        assert_eq!(trial_due(&app, &next).await, None);
    }

    /// Free owners get one 30-day widget trial covering all their agents, starting at the first
    /// widget turned on; after it widgets pause (settings and chats kept) until the owner's
    /// plan includes widgets, which a second sign-in changes for the widget's next request.
    #[tokio::test]
    async fn the_widget_trial_runs_once_then_pauses_until_the_owner_has_plus() {
        const DAY: u64 = 86_400;
        let (_root, app) = crate::runtime_tests::fixture().await;
        let mut free = app.store.entitlement_tier("free").await.unwrap().unwrap();
        let free_revision = free.revision;
        free.owner_limits.widgets = Some(Widgets::Trial);
        free.owner_limits.widget_trial_days = Some(30);
        free.owner_limits.widget_trial_notice_days = Some(7);
        app.store
            .save_entitlement_tier(free, free_revision)
            .await
            .unwrap();
        app.store
            .save_entitlement_tier(
                crate::access::Tier {
                    id: "plus".into(),
                    revision: 0,
                    model_policy: None,
                    max_sessions: 100,
                    max_active_runs: 25,
                    daily_turns: None,
                    owner_limits: crate::access::OwnerLimits {
                        widgets: Some(Widgets::Yes),
                        ..Default::default()
                    },
                },
                0,
            )
            .await
            .unwrap();
        let owner = widget_member(&app, "trial-owner").await;
        let created = |name: &'static str| {
            let app = app.clone();
            let owner = owner.clone();
            async move {
                let Json(created) = crate::agents_api::create_agent(
                    State(app),
                    Extension(json!({"_user_id":owner})),
                    Json(crate::agents_api::NewAgent {
                        client_request_id: format!("{name}-request"),
                        name: name.into(),
                        description: None,
                    }),
                )
                .await
                .unwrap();
                created["id"].as_str().unwrap().to_owned()
            }
        };
        let agent = created("Trial agent").await;
        let second = created("Second trial agent").await;
        let visitor = widget_member(&app, "trial-visitor").await;
        app.store
            .set_agent_membership(&visitor, &agent, crate::access::Relationship::Caller, 0)
            .await
            .unwrap();
        let owner_cookie = trial_sign_in(&app, &owner).await;
        let admin_cookie = trial_sign_in(&app, "admin").await;
        let embed_uri = format!("/api/v3/agents/{agent}/embed");
        let descriptor_uri =
            format!("/api/v3/embed/{agent}/descriptor?origin=https%3A%2F%2Fexample.com");
        let config = |revision: u64, enabled: bool| {
            json!({"expected_revision":revision,"config":{"enabled":enabled,
                "allowed_origins":["https://example.com"]}})
        };
        let turn = |revision: u64, enabled: bool| {
            let app = app.clone();
            let (uri, cookie, body) = (
                embed_uri.clone(),
                owner_cookie.clone(),
                config(revision, enabled),
            );
            async move { trial_call(&app, "PUT", &uri, ("cookie", &cookie), body).await }
        };
        // Whether a public widget route answered "paused" (the test fixture has no chat UI
        // configuration, so an allowed descriptor may still fail later for that reason).
        let public = |uri: String| {
            let app = app.clone();
            async move {
                let (status, body) = trial_call(&app, "GET", &uri, ("none", ""), Value::Null).await;
                status == StatusCode::SERVICE_UNAVAILABLE
                    && body["error"].as_str().is_some_and(|e| e.contains("paused"))
            }
        };

        // Not started: the page offers the trial; nothing serves yet.
        let (status, page) = trial_call(
            &app,
            "GET",
            &embed_uri,
            ("cookie", &owner_cookie),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            page["widget_plan"],
            json!({"plan":"trial","state":"not_started","days":30,"serves":false})
        );
        assert_eq!(
            app.store
                .accounts_repository()
                .widget_trial_started(&owner)
                .await
                .unwrap(),
            None
        );

        // Turning the first widget on starts the trial: account start, then a due row 7 days
        // before its end; the widget serves.
        let before = now();
        let (status, saved) = turn(0, true).await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        let started = app
            .store
            .accounts_repository()
            .widget_trial_started(&owner)
            .await
            .unwrap()
            .unwrap();
        assert!(started >= before && started <= now());
        assert_eq!(saved["widget_plan"]["state"], "running");
        assert_eq!(saved["widget_plan"]["ends_at"], started + 30 * DAY);
        assert_eq!(trial_due(&app, &owner).await, Some(started + 23 * DAY));
        assert!(!public(descriptor_uri.clone()).await);
        let me = trial_me(&app, &visitor, &agent).await;
        assert_eq!(me.0, StatusCode::OK, "{}", me.1);
        assert!(trial_issue(&app, &visitor, &agent).await.is_ok());

        // It never restarts: off and on again, or another agent turned on, keeps the start.
        assert_eq!(turn(1, false).await.0, StatusCode::OK);
        assert_eq!(turn(2, true).await.0, StatusCode::OK);
        let (status, other) = trial_call(
            &app,
            "PUT",
            &format!("/api/v3/agents/{second}/embed"),
            ("cookie", &owner_cookie),
            config(0, true),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(other["widget_plan"]["ends_at"], started + 30 * DAY);
        assert_eq!(
            app.store
                .accounts_repository()
                .widget_trial_started(&owner)
                .await
                .unwrap(),
            Some(started)
        );

        // A session of the visitor, to show chats are kept through the pause.
        app.store
            .for_user(&visitor)
            .await
            .unwrap()
            .put(
                "session:trial-chat",
                &json!({"id":"trial-chat","agent_id":agent}),
            )
            .await
            .unwrap();

        // The notices: 7 days before the end, then at the end; the row then goes.
        let ends = started + 30 * DAY;
        assert_eq!(
            widget_trial_notices(&app, started + 23 * DAY - 1)
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            widget_trial_notices(&app, started + 23 * DAY)
                .await
                .unwrap(),
            1
        );
        assert_eq!(trial_due(&app, &owner).await, Some(ends));
        assert_eq!(
            widget_trial_notices(&app, started + 23 * DAY)
                .await
                .unwrap(),
            0
        );
        assert_eq!(widget_trial_notices(&app, ends).await.unwrap(), 1);
        assert_eq!(trial_due(&app, &owner).await, None);
        let notices = app
            .store
            .for_user(&owner)
            .await
            .unwrap()
            .notices()
            .await
            .unwrap();
        let kinds: Vec<_> = notices["notices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["kind"].clone())
            .collect();
        assert_eq!(
            kinds,
            [json!("widget_trial_ended"), json!("widget_trial_ending")]
        );

        // After the end (31 days ago it started): everything a visitor reaches pauses.
        set_trial_start(&app, &owner, now() - 31 * DAY).await;
        assert!(public(descriptor_uri.clone()).await);
        let (status, body) = trial_me(&app, &visitor, &agent).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(
            body["error"]
                .as_str()
                .unwrap_or_default()
                .contains("paused"),
            "{body}"
        );
        assert_eq!(
            trial_issue(&app, &visitor, &agent).await.unwrap_err().0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        let challenge = trial_call(
            &app,
            "POST",
            &format!("/api/v3/embed/{agent}/challenge"),
            ("none", ""),
            json!({"origin":"https://example.com","code_challenge":"a".repeat(43)}),
        )
        .await;
        assert_eq!(challenge.0, StatusCode::SERVICE_UNAVAILABLE);
        // Settings stay and can still be saved; turning one back on is refused.
        let (status, page) = trial_call(
            &app,
            "GET",
            &embed_uri,
            ("cookie", &owner_cookie),
            Value::Null,
        )
        .await;
        assert_eq!(
            (status, page["config"]["enabled"].clone()),
            (StatusCode::OK, json!(true))
        );
        assert_eq!(page["widget_plan"]["state"], "ended");
        assert_eq!(turn(3, true).await.0, StatusCode::OK);
        assert_eq!(turn(4, false).await.0, StatusCode::OK);
        let (status, refused) = turn(5, true).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(refused["error"]
            .as_str()
            .unwrap_or_default()
            .contains("trial has ended"));
        assert_eq!(turn(5, true).await.0, StatusCode::CONFLICT);
        assert_eq!(
            trial_call(
                &app,
                "PUT",
                &format!("/api/v3/agents/{second}/embed"),
                ("cookie", &owner_cookie),
                config(1, true)
            )
            .await
            .0,
            StatusCode::OK
        );
        assert!(app
            .store
            .for_user(&visitor)
            .await
            .unwrap()
            .get("session:trial-chat")
            .await
            .unwrap()
            .is_some());

        // Plus from the administrator's second sign-in: the widget's next request serves, and
        // the owner may turn widgets on again.
        let set_tier = |tier: &'static str| {
            let app = app.clone();
            let (owner, admin) = (owner.clone(), admin_cookie.clone());
            async move {
                let current = app.store.account_by_id(&owner).await.unwrap().unwrap();
                trial_call(&app, "PUT", &format!("/api/v3/admin/access/accounts/{owner}"), ("cookie", &admin),
                    json!({"expected_revision":current["access_revision"],"status":"active","tier_id":tier})).await.0
            }
        };
        // The second agent's widget stayed on through the pause; nothing about it changes here.
        app.store
            .set_agent_membership(&visitor, &second, crate::access::Relationship::Caller, 0)
            .await
            .unwrap();
        assert_eq!(
            trial_me(&app, &visitor, &second).await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(set_tier("plus").await, StatusCode::OK);
        assert_eq!(trial_me(&app, &visitor, &second).await.0, StatusCode::OK);
        assert!(trial_issue(&app, &visitor, &second).await.is_ok());
        assert_eq!(turn(5, true).await.0, StatusCode::OK);
        assert!(!public(descriptor_uri.clone()).await);
        assert_eq!(trial_me(&app, &visitor, &agent).await.0, StatusCode::OK);
        // A widget's owner cannot change its own plan.
        let visitor_cookie = trial_sign_in(&app, &visitor).await;
        assert_eq!(
            trial_call(
                &app,
                "PUT",
                &format!("/api/v3/admin/access/accounts/{owner}"),
                ("cookie", &visitor_cookie),
                json!({"expected_revision":1,"status":"active","tier_id":"free"})
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );

        // Plus ends: paused again at once, and no second trial.
        assert_eq!(set_tier("free").await, StatusCode::OK);
        assert_eq!(
            trial_me(&app, &visitor, &second).await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            trial_me(&app, &visitor, &agent).await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert!(public(descriptor_uri.clone()).await);
        assert_eq!(turn(6, false).await.0, StatusCode::OK);
        assert_eq!(turn(7, true).await.0, StatusCode::CONFLICT);
        assert!(
            app.store
                .accounts_repository()
                .widget_trial_started(&owner)
                .await
                .unwrap()
                .unwrap()
                < now() - 30 * DAY
        );
        assert_eq!(trial_due(&app, &owner).await, None);

        // An administrator-owned agent's widget has no trial and serves.
        let admin = json!({"_user_id":"admin"});
        let _ = config_put(
            State(app.clone()),
            Extension(admin.clone()),
            Path("shared_default".into()),
            Json(config(0, true)),
        )
        .await
        .unwrap();
        assert!(
            !public(
                "/api/v3/embed/shared_default/descriptor?origin=https%3A%2F%2Fexample.com".into()
            )
            .await
        );
        assert_eq!(
            trial_me(&app, &visitor, "shared_default").await.0,
            StatusCode::OK
        );
        assert_eq!(
            app.store
                .accounts_repository()
                .widget_trial_started("admin")
                .await
                .unwrap(),
            None
        );
        let Json(page) = config_get(
            State(app.clone()),
            Extension(admin),
            Path("shared_default".into()),
        )
        .await
        .unwrap();
        assert_eq!(
            page["widget_plan"],
            json!({"plan":"included","serves":true})
        );
    }

    /// #432: a widget visitor of an agent owned by an ordinary account is served while the owner
    /// is active, refused (credential check and issuing) once the owner is suspended, and served
    /// again after the owner is reactivated.
    #[tokio::test]
    async fn a_suspended_owners_widget_refuses_its_visitors_until_reactivated() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store
            .save_entitlement_tier(
                crate::access::Tier {
                    id: "plus".into(),
                    revision: 0,
                    model_policy: None,
                    max_sessions: 100,
                    max_active_runs: 25,
                    daily_turns: None,
                    owner_limits: crate::access::OwnerLimits {
                        widgets: Some(Widgets::Yes),
                        ..Default::default()
                    },
                },
                0,
            )
            .await
            .unwrap();
        let owner = widget_member(&app, "suspend-owner").await;
        let set_owner = |status: crate::access::AccountStatus| {
            let (app, owner) = (app.clone(), owner.clone());
            async move {
                let revision = app.store.account_by_id(&owner).await.unwrap().unwrap()
                    ["access_revision"]
                    .as_u64()
                    .unwrap();
                app.store
                    .update_account_access(&owner, revision, status, "plus")
                    .await
                    .unwrap();
            }
        };
        set_owner(crate::access::AccountStatus::Active).await;
        let Json(created) = crate::agents_api::create_agent(
            State(app.clone()),
            Extension(json!({"_user_id":owner})),
            Json(crate::agents_api::NewAgent {
                client_request_id: "suspend-agent-request".into(),
                name: "Suspend agent".into(),
                description: None,
            }),
        )
        .await
        .unwrap();
        let agent = created["id"].as_str().unwrap().to_owned();
        let visitor = widget_member(&app, "suspend-visitor").await;
        app.store
            .set_agent_membership(&visitor, &agent, crate::access::Relationship::Caller, 0)
            .await
            .unwrap();
        let owner_cookie = trial_sign_in(&app, &owner).await;
        let (status, saved) = trial_call(
            &app,
            "PUT",
            &format!("/api/v3/agents/{agent}/embed"),
            ("cookie", &owner_cookie),
            json!({"expected_revision":0,"config":{"enabled":true,
                "allowed_origins":["https://example.com"]}}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{saved}");

        let me = trial_me(&app, &visitor, &agent).await;
        assert_eq!(me.0, StatusCode::OK, "{}", me.1);
        assert!(trial_issue(&app, &visitor, &agent).await.is_ok());

        set_owner(crate::access::AccountStatus::Suspended).await;
        let me = trial_me(&app, &visitor, &agent).await;
        assert_ne!(me.0, StatusCode::OK, "{}", me.1);
        assert!(trial_issue(&app, &visitor, &agent).await.is_err());

        set_owner(crate::access::AccountStatus::Active).await;
        let me = trial_me(&app, &visitor, &agent).await;
        assert_eq!(me.0, StatusCode::OK, "{}", me.1);
        assert!(trial_issue(&app, &visitor, &agent).await.is_ok());
    }
}

#[cfg(test)]
mod shared_scope_tests {
    use super::*;
    #[tokio::test]
    async fn shared_widget_sessions_runs_approvals_and_invites_keep_exact_agent_scope() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let account = app
            .store
            .create_user_account("widget-participant", "fixture-long-password-hash")
            .await
            .unwrap();
        let actor = account["user_id"].as_str().unwrap().to_owned();
        app.store
            .update_account_access(&actor, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        app.store
            .set_agent_membership(
                &actor,
                "shared_default",
                crate::access::Relationship::Caller,
                0,
            )
            .await
            .unwrap();
        app.store
            .put(
                "session:widget-shared",
                &json!({"id":"widget-shared","agent_id":"shared_default"}),
            )
            .await
            .unwrap();
        app.store
            .register_shared_session("admin", "widget-shared", "shared_default")
            .await
            .unwrap();
        crate::runtime_tests::share_chats(&app, true).await;
        app.store
            .shared_join("widget-shared", &actor)
            .await
            .unwrap();
        app.store.put("run:widget-shared-run",&json!({"id":"widget-shared-run","session_id":"widget-shared","agent_id":"shared_default","status":"waiting_approval","pending":{"id":"widget-approval"}})).await.unwrap();
        let mut caller = app.clone();
        caller.store = app.store.for_user(&actor).await.unwrap();
        let doc = json!({"agent_id":"shared_default"});
        for path in [
            "/api/v3/sessions/widget-shared",
            "/api/v3/sessions/widget-shared/events",
            "/api/v3/runs/widget-shared-run/cancel",
            "/api/v3/approvals/widget-approval",
        ] {
            let mut request = Request::builder()
                .uri(path)
                .body(axum::body::Body::empty())
                .unwrap();
            assert!(
                scope_request(&caller, &doc, &mut request).await.is_ok(),
                "{path}"
            );
        }
        let sharing = [
            "",
            "/help/answer",
            "/invitations",
            "/invitations/link",
            "/invitations/link/link",
            "/people-invite",
            "/people-messages",
            "/people-messages/read",
            "/people/anybody",
        ]
        .map(|tail| format!("/api/v3/sessions/widget-shared{tail}"));
        let scoped = |app: App, doc: Value, path: String| async move {
            let mut request = Request::builder()
                .uri(path)
                .body(axum::body::Body::empty())
                .unwrap();
            let answer = scope_request(&app, &doc, &mut request).await;
            answer.err().map(|error| error.0)
        };
        let refused = Some(StatusCode::FORBIDDEN);
        for path in &sharing {
            let (own, another) = (doc.clone(), json!({"agent_id":"another-agent"}));
            assert_eq!(scoped(caller.clone(), own, path.clone()).await, None);
            let answer = scoped(caller.clone(), another, path.clone()).await;
            assert_eq!(answer, refused, "{path}");
        }
        let other = app
            .store
            .create_user_account("widget-outsider", "fixture-long-password-hash")
            .await
            .unwrap();
        let other = other["user_id"].as_str().unwrap();
        app.store
            .update_account_access(other, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        let mut outsider = app.clone();
        outsider.store = app.store.for_user(other).await.unwrap();
        for path in &sharing {
            let answer = scoped(outsider.clone(), doc.clone(), path.clone()).await;
            assert_eq!(answer, refused, "{path}");
        }
        for (path, ok) in [
            ("/api/v3/agents/shared_default/access-summary", true),
            ("/api/v3/agents/another-agent/access-summary", false),
            ("/api/v3/agents/shared_default/members", false),
        ] {
            let mut request = Request::builder()
                .uri(path)
                .body(axum::body::Body::empty())
                .unwrap();
            assert_eq!(
                scope_request(&caller, &doc, &mut request).await.is_ok(),
                ok,
                "{path}"
            );
        }
        // The page leaves a chat it is refused, so a server that cannot answer refuses nothing.
        app.store.app_pool.close().await;
        for path in [sharing[0].as_str(), "/api/v3/runs/widget-shared-run/cancel"] {
            let answer = scoped(caller.clone(), doc.clone(), path.to_owned()).await;
            assert_eq!(answer, Some(StatusCode::INTERNAL_SERVER_ERROR), "{path}");
        }
    }
    /// The widget allowlist is enforced from the matched route before any handler runs: every
    /// registered route and method off the list is refused, every one on it passes the route
    /// check, and a disabled or unapproved guest is refused on every listed route.
    /// The agent's design decides on a website as in the app (user decision 2026-12-23): a guest
    /// renames their own chat, is refused what their level lacks, and reaches nobody else's.
    #[tokio::test]
    async fn a_website_guest_uses_what_their_level_has_on_their_own_chats_only() {
        use tower::ServiceExt;
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        let _ = config_put(State(app.clone()),Extension(json!({"_user_id":"admin"})),Path("shared_default".into()),Json(json!({"expected_revision":0,"config":{"enabled":true,"allowed_origins":["https://example.com"]}}))).await.unwrap();
        let sign_in = || async {
            guest(
                State(app.clone()),
                Path("shared_default".into()),
                None,
                super::tests::widget_page(),
                Json(json!({"origin":"https://example.com"})),
            )
            .await
            .unwrap()
            .0
        };
        let (first, second) = (sign_in().await, sign_in().await);
        // A guest is a visitor: the public files already on screen are theirs.
        assert!(first["web_chat"].is_null());
        let routes = crate::api::router(app.clone());
        let call = |who: &Value, method: &str, path: String, body: Value| {
            let routes = routes.clone();
            let request = Request::builder()
                .method(method)
                .uri(path)
                .header(
                    "authorization",
                    format!("Bearer {}", who["token"].as_str().unwrap()),
                )
                .header("content-type", "application/json")
                .body(axum::body::Body::from(body.to_string()))
                .unwrap();
            async move {
                let response = routes.oneshot(request).await.unwrap();
                let status = response.status();
                let bytes = axum::body::to_bytes(response.into_body(), 256 * 1024)
                    .await
                    .unwrap();
                (
                    status,
                    serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null),
                )
            }
        };
        let (status, made) = call(
            &first,
            "POST",
            "/api/v3/sessions".into(),
            json!({"client_request_id":"one","title":"Mine"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{made}");
        let path = format!("/api/v3/sessions/{}", made["id"].as_str().unwrap());
        let (_, summary) = call(&first, "GET", format!("{path}?view=summary"), json!({})).await;
        let revision = summary["session"]["metadata_revision"].clone();
        let rename =
            json!({"client_request_id":"two","expected_revision":revision,"title":"Order"});
        // Someone else's chat, whatever the level has.
        let (status, _) = call(&second, "PATCH", path.clone(), rename.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = call(
            &first,
            "PATCH",
            path.clone(),
            json!(["two", revision, "Order", null, null, null]),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "only a named field is a change"
        );
        let (status, body) = call(&first, "PATCH", path.clone(), rename).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        // Archive and un-archive are both allowed when the level holds Archive.
        let revision = body["session"]["metadata_revision"].clone();
        let (status, archived) = call(
            &first,
            "POST",
            format!("{path}/archive"),
            json!({"client_request_id":"archive","expected_revision":revision}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{archived}");
        assert_eq!(archived["session"]["status"], "archived");
        let revision = archived["session"]["metadata_revision"].clone();
        // A visitor does not hold the flag control (Dismiss is member-level), so a settle
        // mark is refused here, as is another guest's. Renaming an archived chat is refused.
        let (status, refused) = call(
            &first,
            "PATCH",
            path.clone(),
            json!({"client_request_id":"settle-archived","expected_revision":revision,"settled":true}),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
        let (status, refused) = call(
            &second,
            "PATCH",
            path.clone(),
            json!({"client_request_id":"other-settle","expected_revision":revision,"settled":false}),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
        let (status, refused) = call(
            &first,
            "PATCH",
            path.clone(),
            json!({"client_request_id":"rename-archived","expected_revision":revision,"title":"Nope"}),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
        let (status, restored) = call(
            &first,
            "POST",
            format!("{path}/unarchive"),
            json!({"client_request_id":"unarchive","expected_revision":revision}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{restored}");
        assert_eq!(restored["session"]["status"], "active");
        assert_eq!(restored["session"]["settled"], false);
        // A level without Archive may do neither: the Simple setup gives Archive to Operators only.
        let agent = app.store.for_agent("shared_default").await.unwrap();
        webagent_chat::agent_config::save(
            &agent.agent_pool,
            &agent,
            "shared_default",
            webagent_chat::controls::DOCUMENT,
            webagent_chat::agent_config::Change::Patch(&json!({"setup":"simple"})),
            0,
            &webagent_chat::controls::live_value().unwrap(),
            "admin",
            1,
        )
        .await
        .unwrap();
        let revision = restored["session"]["metadata_revision"].clone();
        for tail in ["/archive", "/unarchive"] {
            let (status, body) = call(
                &first,
                "POST",
                format!("{path}{tail}"),
                json!({"client_request_id":"refused","expected_revision":revision}),
            )
            .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{tail} {body}");
        }
        // Visitors have no Fork, sub-agents or Main Notes here; deleting is on no website.
        for (method, tail, body) in [
            ("POST", "/fork", json!({})),
            ("GET", "/tree", json!({})),
            ("POST", "/compact", json!({"client_request_id":"three"})),
            ("POST", "/runs/any/report", json!({})),
            ("DELETE", "", json!({})),
        ] {
            let (status, body) = call(&first, method, format!("{path}{tail}"), body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {tail} {body}");
        }
        let (status, _) = call(
            &first,
            "GET",
            "/api/v3/models/agents/shared_default/main-notes".into(),
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    #[tokio::test]
    async fn widget_credentials_reach_only_allowlisted_routes() {
        use crate::api::credential_routes::{tests::registered, widget_may, ROUTES};
        use crate::api::router;
        use tower::ServiceExt;
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        let _ = config_put(State(app.clone()),Extension(json!({"_user_id":"admin"})),Path("shared_default".into()),Json(json!({"expected_revision":0,"config":{"enabled":true,"allowed_origins":["https://example.com"]}}))).await.unwrap();
        let issued = guest(
            State(app.clone()),
            Path("shared_default".into()),
            None,
            super::tests::widget_page(),
            Json(json!({"origin":"https://example.com"})),
        )
        .await
        .unwrap()
        .0;
        let token = issued["token"].as_str().unwrap().to_owned();
        let user = issued["user"]["user_id"].as_str().unwrap().to_owned();
        // `{id}` → a fixture value; a run action must name a real action.
        let concrete = |pattern: &str| {
            pattern
                .split('/')
                .map(|part| match part {
                    "{action}" => "cancel",
                    part if part.starts_with('{') => "fixture-id",
                    part => part,
                })
                .collect::<Vec<_>>()
                .join("/")
        };
        // One router for every call: building it costs about 30 ms and the test makes about 500
        // calls. Clones share the same routes and state, as separate builds from `app` would.
        let routes = router(app.clone());
        let call = |method: &str, path: &str| {
            let routes = routes.clone();
            let request = Request::builder()
                .method(method)
                .uri(path)
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(axum::body::Body::from("{}"))
                .unwrap();
            async move { routes.oneshot(request).await.unwrap() }
        };
        let route_refused = |response: axum::response::Response| async move {
            if response.status() != StatusCode::FORBIDDEN {
                return false;
            }
            let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
                .await
                .unwrap();
            String::from_utf8_lossy(&body).contains("Not available in the embedded chat")
        };
        // Refused side: every signed-in route and registered method that is not on the list.
        let mut refused = 0;
        for (path, (methods, signed)) in registered() {
            for method in methods.iter().filter(|_| signed) {
                let method = axum::http::Method::from_bytes(method.as_bytes()).unwrap();
                if widget_may(&method, Some(&path)) {
                    continue;
                }
                let response = call(method.as_str(), &concrete(&path)).await;
                assert!(
                    route_refused(response).await,
                    "{method} {path} was not refused"
                );
                refused += 1;
            }
        }
        assert!(refused > 300, "only {refused} routes were tried");
        for (method, path) in [("POST", "/api/v3/feedback"), ("GET", "/api/v3/auth/me")] {
            assert!(
                route_refused(call(method, path).await).await,
                "{method} {path}"
            );
        }
        // Allowed side: every listed route and method passes the route check (the handler or
        // the agent binding may still answer for its own reasons), and the basics succeed.
        let listed: Vec<(String, String)> = ROUTES
            .iter()
            .flat_map(|route| {
                route
                    .widget_methods()
                    .map(move |method| (method.to_owned(), concrete(route.path)))
            })
            .collect();
        // 65: sign-out, which ends only the credential it is called with (website pass, plan accepted 2026-12-28).
        // Before it 64: the browser in the chat for signed-in people (user decision 2026-12-31). Before it 57: unarchive follows archive for widget visitors (Action::Archive). Before it 56: links,
        // people and the answer to the agent's request for help. Before them 47: Report an issue follows the level too. Before it 46: the chat actions a member level may hold (user decision 2026-12-23), checked per
        // level in `website_action`. Before them 38: a signed-in person answers their own issue
        // report card in the widget; the handler refuses guests.
        assert_eq!(
            listed.len(),
            65,
            "the routes a website chat may call changed: confirm that with the user, then set this count and \
             `allowed.len()` in src/api/credential_routes_tests.rs"
        );
        // The widget opens its visitor's Main Chat with its own agent only.
        assert_eq!(
            call("POST", "/api/v3/models/agents/other-agent/main-chat/open")
                .await
                .status(),
            StatusCode::FORBIDDEN
        );
        for (method, path) in &listed {
            let response = call(method, path).await;
            assert_ne!(
                response.status(),
                StatusCode::UNAUTHORIZED,
                "{method} {path}"
            );
            assert!(
                !route_refused(response).await,
                "{method} {path} was refused"
            );
        }
        for (method, path) in [
            ("GET", "/api/v3/user/status"),
            ("GET", "/api/v3/sessions"),
            ("GET", "/api/v3/agents/shared_default/access-summary"),
        ] {
            assert_eq!(
                call(method, path).await.status(),
                StatusCode::OK,
                "{method} {path}"
            );
        }
        // Unapproved (pending), then disabled: refused on every listed route.
        for status in [
            crate::access::AccountStatus::Pending,
            crate::access::AccountStatus::Disabled,
        ] {
            let current = app.store.account_by_id(&user).await.unwrap().unwrap()["access_revision"]
                .as_u64()
                .unwrap();
            app.store
                .update_account_access(&user, current, status, crate::access::ANONYMOUS_TIER)
                .await
                .unwrap();
            for (method, path) in &listed {
                assert_eq!(
                    call(method, path).await.status(),
                    StatusCode::UNAUTHORIZED,
                    "{status:?} {method} {path}"
                );
            }
        }
    }
}
