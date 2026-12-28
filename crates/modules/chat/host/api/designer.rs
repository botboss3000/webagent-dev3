//! The Chat designer's hidden sessions (docs/designer-agent.md): one short private session with the app's Designer
//! agent per clicked element, never listed, counted or shown to anyone else, and erased 24 hours after creation.
//! Proposals the Designer makes reach only this session's own page (`projection`).
use super::*;
use crate::store::session::ChatSessionStoreExt;
use axum::Extension;
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore};
use webagent_engine::due;

/// What the page refuses to start a Designer session for.
pub(crate) const NOT_HERE: &str = "This agent is used from the Chat designer";

/// The module-state key of a hidden session's latest proposal.
pub(crate) fn proposal_key(sid: &str) -> String {
    format!("designer:{sid}")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignerSessionBody {
    target_agent: String,
    element: String,
    #[serde(default)]
    task: DesignerTask,
}

/// What the page wants from the Designer. Each task has a mode of the Designer agent, with its own instructions and,
/// when its Model page names one, its own model. A mode never changes tools, permissions or limits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignerTask {
    /// Change the clicked element's look.
    #[default]
    Element,
    /// Make a picture for it ("Make with AI").
    Picture,
}

impl DesignerTask {
    /// The id of its mode on the Designer agent.
    fn mode(self) -> &'static str {
        match self {
            Self::Element => "element",
            Self::Picture => "picture",
        }
    }
}

/// `POST /designer/sessions`: a new hidden session with the Designer for one element of an agent the caller manages.
/// Unassigned setting, guests and agents the caller does not manage all answer as absent, before any model call.
pub(crate) async fn create(
    // The request's own `App`, scoped to the signed-in person like every other user route: the router's state is
    // the default user's, and checking rights with it refused members (`check="manages"`) and let a member name an
    // agent the default user owns.
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Json(body): Json<DesignerSessionBody>,
) -> Api {
    create_for(
        &app,
        &identity,
        webagent_configuration::designer::assigned(),
        &body,
    )
    .await
}

/// `create` with the assigned Designer passed in (the setting is one process-wide file, so tests pass it here).
async fn create_for(
    app: &App,
    identity: &Value,
    designer: Option<String>,
    body: &DesignerSessionBody,
) -> Api {
    let Some(designer) = designer else {
        return Err(session_refused("off"));
    };
    if identity["_role"] == "guest" {
        return Err(session_refused("guest"));
    }
    // A hidden session's runs decide only the Designer's own tools (`DESIGNER_RUN_TOOLS`, read
    // from the session's mark), so other tools on for the agent are left out, not refused. The
    // log names them for the owner, who may want them off anyway.
    // Only for this log line: a failed read never refuses the person.
    match tools_beyond(app, &designer).await {
        Ok(beyond) if !beyond.is_empty() => tracing::info!(
            tools = beyond.join(","),
            "Designer agent: tools beyond its own are left out of its hidden sessions"
        ),
        Ok(_) => {}
        Err(ApiError(status, _)) => tracing::warn!(
            %status,
            "Designer agent: its tool listing could not be read; the session is made anyway"
        ),
    }
    create_with(app, identity, &designer, body).await
}

/// How long a new unused hidden session is spared when the next one is made: its first message may still be being
/// admitted (a click on another element, or a second tab, meanwhile).
const SPARE_SECONDS: i64 = 120;

/// How long the page keeps an element locked while the Designer works; a later answer still arrives.
const UNLOCK_SECONDS: u64 = 15;

/// `GET /designer`: whether the Chat designer's Ask tab is offered to this caller, and for how long it locks an
/// element. `available` says the Designer agent takes requests; `matcher` says the page's own settings matcher
/// (`designer-matcher.js`, no model, no session) may run, which is every signed-in non-guest, so the Ask tab shows
/// also while the Designer is off for them (docs/designer-agent.md "The settings matcher"). Nothing about the Designer agent itself (which one, its tools) is shown. Offered only to the Designer's
/// `audience` (administrators unless set to everyone), read from the caller's own account as the request's `App`
/// gives it.
pub(crate) async fn status(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
) -> Api {
    let assigned = webagent_configuration::designer::assigned().is_some();
    Ok(Json(status_for(
        &identity,
        assigned && in_audience(&app).await,
    )))
}

/// Whether the person `app` acts for is in the Designer's audience
/// ([`webagent_access::authority::designer_audience_admits`], the same decision
/// `designer_member_access` makes for sessions and runs). An unreadable account is not.
async fn in_audience(app: &App) -> bool {
    app.store
        .account_by_id(app.store.current_user_id())
        .await
        .ok()
        .flatten()
        .and_then(|account| webagent_access::Principal::from_account(&account).ok())
        .is_some_and(|principal| webagent_access::authority::designer_audience_admits(&principal))
}

fn status_for(identity: &Value, assigned: bool) -> Value {
    let member = identity["_role"] != "guest";
    json!({"available": assigned && member, "matcher": member, "unlock_seconds": UNLOCK_SECONDS})
}

fn absent() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "Designer unavailable".into())
}

/// [`absent`] for a session request, logging which check refused (never who asked or what they wrote).
fn session_refused(check: &'static str) -> ApiError {
    tracing::info!(check, "Designer session refused");
    absent()
}

/// A strictly increasing millisecond stamp for each session made, so sessions made in the same millisecond still
/// have a certain order (the API is one process; after a restart the clock is past the last stamp).
fn next_order() -> i64 {
    use std::sync::atomic::{AtomicI64, Ordering};
    static LAST: AtomicI64 = AtomicI64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let previous = LAST
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |last| {
            Some(now.max(last + 1))
        })
        .unwrap_or_default();
    now.max(previous + 1)
}

/// `create` once the setting and the Designer's tools are known good.
async fn create_with(
    app: &App,
    identity: &Value,
    designer: &str,
    body: &DesignerSessionBody,
) -> Api {
    if identity["_role"] == "guest" {
        return Err(session_refused("guest"));
    }
    let element = body.element.trim();
    if element.is_empty()
        || element.len() > 128
        || !element
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
    {
        return Err(bad("Invalid element"));
    }
    let user = app.store.current_user_id().to_owned();
    let manages = app
        .store
        .agent_authority(&user, &body.target_agent)
        .await
        .is_ok_and(|r| r["can_manage"] == true);
    if !manages {
        return Err(session_refused("manages"));
    }
    // The person's message limits with the Designer, before anything is made (no model call either).
    // The built-in Designer lets the person in at its Member level for their own hidden chats, which
    // this one will be (`chat_access::live_access` grants the same once it exists).
    let access = if designer == webagent_configuration::designer::AGENT {
        app.store.designer_member_access(&user, designer).await
    } else {
        app.store.live_access(&user, designer).await
    };
    let access = match access {
        Ok(access) if access.admitted() => access,
        Ok(_) => return Err(session_refused("not_admitted")),
        Err(_) => return Err(session_refused("access_error")),
    };
    crate::api::agent_members::enforce_turn_limits(
        app,
        &user,
        designer,
        &access.agent_owner_id,
        &access.capability_level,
        &access.owner_totals(),
        access.owner_catalog.paying,
    )
    .await?;
    let now = crate::now() as i64;
    // Expired ones go first, so the deadline below is the true next one.
    let next = app.store.expire_hidden_sessions(now).await?;
    let deadline = |next: Option<i64>| {
        let mine = now + webagent_store_host::session::HIDDEN_SESSION_SECONDS;
        Some(next.map_or(mine, |at| at.min(mine)).max(0) as u64)
    };
    // The deadline is written before the session exists and again after it, so neither a failure between the two
    // writes nor a pass clearing the row meanwhile can leave a session that is never erased.
    due::set(
        &app.store.app_pool,
        &user,
        due::HIDDEN_EXPIRY,
        deadline(next),
    )
    .await?;
    let mut prepared = super::chat_sessions::prepare_designer_session(app, designer).await?;
    // A Designer without the task's mode still works, in its default one.
    let mode = body.task.mode();
    let modes = crate::agents_api::modes_config(&app.store, designer).await?;
    let has_mode = webagent_agents::modes::resolve(&modes, mode).is_ok();
    if !has_mode {
        tracing::warn!(
            mode,
            "The Designer agent has no mode for this task; its default mode is used"
        );
    }
    for (key, value) in prepared.docs.iter_mut() {
        if key.starts_with("session_mode:") {
            if has_mode {
                value["execution_mode"] = json!(mode);
            }
            // Nobody can answer an approval here, so tools set to ask run, as in Auto (`for_execution_mode`). Off
            // tools stay off, only `DESIGNER_RUN_TOOLS` are decided at all, and `may_generate` limits the paid one.
            value["unattended"] = json!(true);
        }
        if key.starts_with("session:") {
            value["designer_hidden"] = json!(true);
            value["designer_target"] = json!(body.target_agent);
            value["designer_element"] = json!(element);
            // Private whatever the agent's own setting: its operators, the administrator included, cannot read it.
            value["conversation_privacy"] = json!("private");
            value[webagent_store_host::session::DESIGNER_ORDER] = json!(next_order());
        }
    }
    let sid = prepared.result["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    app.store
        .atomic_docs_event(prepared.docs, &sid, "session_created", &prepared.result)
        .await?;
    super::chat_sessions::finish_session_creation(&app.store, &prepared.result).await?;
    // Unused ones beyond the newest few go, so the number of sessions is bounded by the message limits. The one
    // just made is always kept, whatever the clock says.
    app.store
        .erase_unused_hidden_sessions(now - SPARE_SECONDS, &sid)
        .await?;
    due::set(
        &app.store.app_pool,
        &user,
        due::HIDDEN_EXPIRY,
        deadline(next),
    )
    .await?;
    Ok(Json(
        json!({"id": sid, "agent_id": designer, "target_agent": body.target_agent, "element": element}),
    ))
}

/// The same validator as a save, on the saved look plus this change. Only components and styles of the `web` look
/// exist there: its `controls` component is the buttons' look, while the rights document (also named `controls`)
/// is a separate record this tool never writes, and prompts, abilities and models cannot be named. Returns the
/// actions the change takes away from people: a button missing from every list is in the warehouse, and the server
/// then refuses its action (`webagent_chat::controls::placed`), so the page must say so before Save.
fn check_proposal(base: &Value, saved: &Value, args: &ProposeArgs) -> Result<Vec<String>, String> {
    let summary = args.summary.trim();
    if summary.is_empty()
        || summary.chars().count() > 200
        || args.chips.len() > 3
        || args
            .chips
            .iter()
            .any(|chip| chip.trim().is_empty() || chip.chars().count() > 60)
    {
        return Err("A summary of at most 200 characters and up to 3 chips of 60".into());
    }
    let patch = args.patch.as_object().ok_or("patch must be an object")?;
    // An empty patch is a no-change answer: the summary says why, and the page shows only that line.
    if patch.is_empty() {
        return Ok(Vec::new());
    }
    let mut merged = saved.as_object().cloned().unwrap_or_default();
    webagent_chat::agent_config::merge_design_patch(&mut merged, patch);
    let merged = Value::Object(merged);
    webagent_chat::agent_config::validate(
        webagent_chat::agent_config::WEB_DOCUMENT,
        base,
        &merged,
    )?;
    let after = webagent_chat::controls::placed(base, &merged);
    Ok(webagent_chat::controls::placed(base, saved)
        .into_iter()
        .filter(|control| !after.contains(control))
        .collect())
}

/// The settings descriptors that name each part's allowed values (`config/web/chat-ui.settings.json`).
const SETTINGS: &str = "config/web/chat-ui.settings.json";

/// One component of the web look: its saved values resolved per layer and the settings that say what each key
/// accepts. An unknown name is refused with the list of names.
fn read_element(base: &Value, saved: &Value, element: &str) -> Value {
    let names: Vec<String> = webagent_webapp::web_config::registry(base)
        .map(|registry| registry.into_keys().collect())
        .unwrap_or_default();
    if !names.iter().any(|name| name == element) {
        return json!({"status": "denied", "output": {
            "error": "Unknown element; use one of these component names", "elements": names}});
    }
    let effective = webagent_webapp::web_config::effective(base, saved);
    let prefix = format!("/{element}/");
    let allowed: Vec<Value> = webagent_configuration::live::parsed(SETTINGS, 1024 * 1024, |bytes| {
        Ok(serde_json::from_slice::<Value>(bytes)?)
    })
    .ok()
    .and_then(|file| file["settings"].as_array().cloned())
    .unwrap_or_default()
    .into_iter()
    .filter(|setting| {
        setting["overlay_pointer"]
            .as_str()
            .is_some_and(|pointer| pointer.starts_with(&prefix))
    })
    .map(|setting| {
        json!({"pointer": setting["overlay_pointer"], "type": setting["type"], "enum": setting["enum"],
            "min": setting["min"], "max": setting["max"], "unit": setting["unit"], "enum_from": setting["enum_from"], "parameters": setting["parameters"],
            "description": setting["description"]})
    })
    .collect();
    json!({"status": "success", "output": {
        "element": element,
        "saved": effective["components"][element],
        "allowed": allowed,
        "note": "saved is the agent's saved look; the person's unsaved draft may differ, and its values come with their message."
    }})
}

/// Tools the Designer agent may have besides its own: reading its skills, and making a picture with the Image model
/// (paid, so [`may_generate`] limits it for those who do not manage the Designer).
const ALSO_ALLOWED: [&str; 3] = ["list_skills", "load_skill", "generate_image"];

/// The tools the Designer agent can use (read as its owner, from its Abilities page) beyond [`TOOLS`] and
/// [`ALSO_ALLOWED`]; a tool without a readable permission counts as usable, a runtime control is no tool.
async fn tools_beyond(app: &App, designer: &str) -> std::result::Result<Vec<String>, ApiError> {
    // Read as the Designer's owner, whoever is asking: a member does not manage that agent, and the listing is used
    // only for this check, never returned to the caller.
    let view = admin_agent_view(app, designer).await?;
    let owner: Option<String> =
        sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
            .bind(designer)
            .fetch_optional(&app.store.app_pool)
            .await
            .map_err(anyhow::Error::from)?;
    let owner = owner.ok_or_else(absent)?;
    let listing = crate::api::ability_admin::read(
        State(view),
        Extension(json!({"_user_id": owner})),
        Path(designer.to_owned()),
    )
    .await?;
    Ok(beyond_allowed(&listing.0["abilities"]))
}

fn beyond_allowed(abilities: &Value) -> Vec<String> {
    let mut beyond: Vec<String> = abilities
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|ability| ability["tools"].as_array())
        .flatten()
        // A runtime control (publish_main_message) is the run loop's own locked reply, not a tool to turn off.
        .filter(|tool| tool["runtime_control"] != true)
        .filter(|tool| tool["effective"]["permission"] != "off")
        .filter_map(|tool| tool["name"].as_str())
        .filter(|name| !TOOLS.contains(name) && !ALSO_ALLOWED.contains(name))
        .map(str::to_owned)
        .collect();
    beyond.sort();
    beyond.dedup();
    beyond
}

/// Makes the built-in Designer agent at start when absent: a failure is logged and leaves the Designer unavailable,
/// never stops the start. Returns whether it is there.
pub(crate) async fn start_designer_agent(store: &crate::store::Store) -> bool {
    use crate::agent_storage::AgentStorageStoreExt;
    match store.ensure_designer_agent().await {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(%error, "built-in Designer agent not created; the Designer stays unavailable");
            false
        }
    }
}

/// The every-minute pass: each account whose oldest hidden session reached 24 hours loses it, whether or not it has
/// been active since. A failed visit keeps its row, so the next minute retries it.
pub(crate) async fn expire_due(app: &App, now: u64) -> anyhow::Result<usize> {
    let mut visited = 0;
    for user in due::passed(&app.store.app_pool, due::HIDDEN_EXPIRY, now).await? {
        // One account that fails keeps its row and is retried next minute; the others still go ahead.
        match expire_account(app, &user, now).await {
            Ok(()) => visited += 1,
            Err(error) => {
                tracing::warn!(%error, "Hidden designer sessions of one account not erased")
            }
        }
    }
    Ok(visited)
}

async fn expire_account(app: &App, user: &str, now: u64) -> anyhow::Result<()> {
    let store = app.store.for_user(user).await?;
    let now = i64::try_from(now).unwrap_or(i64::MAX);
    let next = store.expire_hidden_sessions(now).await?;
    let at = |next: Option<i64>| next.map(|at| at.max(0) as u64);
    due::set(&app.store.app_pool, user, due::HIDDEN_EXPIRY, at(next)).await?;
    if next.is_none() {
        // A session made while this pass ran: read again after clearing, so its deadline is not lost.
        let again = store.expire_hidden_sessions(now).await?;
        if again.is_some() {
            due::set(&app.store.app_pool, user, due::HIDDEN_EXPIRY, at(again)).await?;
        }
    }
    Ok(())
}

/// Refuses a message to the assigned Designer agent in any session the designer route did not make (ordinary chats,
/// share links, delegation, widgets and chats made before the agent was assigned).
pub(crate) fn admit(agent: &str, session: &Value) -> std::result::Result<(), ApiError> {
    admit_with(
        webagent_configuration::designer::assigned().as_deref(),
        agent,
        session,
    )
}

/// Whether a new session with `agent` is refused: only the designer route may start one with the assigned Designer.
/// The built-in Designer never gets an ordinary chat, on or off.
pub(crate) fn refuses_session(assigned: Option<&str>, agent: &str, designer_route: bool) -> bool {
    !designer_route && (assigned == Some(agent) || agent == webagent_configuration::designer::AGENT)
}

/// Whether an agent list shows `agent`: the assigned Designer only to those who manage it (owner, administrators).
pub(crate) fn listed(assigned: Option<&str>, agent: &str, can_manage: bool) -> bool {
    can_manage || (assigned != Some(agent) && agent != webagent_configuration::designer::AGENT)
}

/// As [`refuses_session`]: a message to the built-in Designer outside its hidden chats is refused on
/// or off, because there the person who writes pays for its calls, never its owner.
fn admit_with(
    designer: Option<&str>,
    agent: &str,
    session: &Value,
) -> std::result::Result<(), ApiError> {
    if refuses_session(designer, agent, session["designer_hidden"] == true) {
        return Err(ApiError(StatusCode::FORBIDDEN, NOT_HERE.into()));
    }
    Ok(())
}

/// The snapshot's `designer_proposal`: the hidden session's latest unexpired proposal, only for the person it is for.
pub(crate) async fn projection(app: &App, sid: &str, session: &Value) -> Value {
    if session["designer_hidden"] != true {
        return Value::Null;
    }
    let Ok(saved) = app.store.module_state(&proposal_key(sid)).await else {
        return Value::Null;
    };
    let proposal = saved["state"].clone();
    let fresh = proposal["expires_at"]
        .as_i64()
        .is_some_and(|at| at > crate::now() as i64);
    if !fresh || proposal["actor_id"] != app.store.current_user_id() {
        return Value::Null;
    }
    proposal
}

/// A saved proposal as the page reads it from the snapshot's `designer_proposal`
/// (`designer-answers.json` holds its keys for the page's test).
#[allow(clippy::too_many_arguments)]
fn proposal_record(
    proposal_id: &str,
    rid: &str,
    element: &Value,
    user: &str,
    target: &str,
    sid: &str,
    patch: &Value,
    summary: &str,
    chips: &Value,
    removes: &Value,
    now: i64,
) -> Value {
    json!({
        "proposal_id": proposal_id,
        "request_id": rid,
        "element": element,
        "actor_id": user,
        "target_agent": target,
        "session_id": sid,
        "patch": patch,
        "summary": summary,
        "chips": chips,
        "removes": removes,
        "created_at": now,
        "expires_at": now + PROPOSAL_SECONDS,
    })
}

/// The Designer's tools, run only inside a hidden session (docs/designer-agent.md "Tools").
pub(crate) const TOOLS: &[&str] = webagent_native_catalog::tool_lists::DESIGNER;
/// How long a proposal waits for its page: a late answer still lands after the page unlocks the element.
const PROPOSAL_SECONDS: i64 = 300;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProposeArgs {
    /// A JSON merge patch over the designed agent's saved `web` look (components and styles only).
    patch: Value,
    summary: String,
    #[serde(default)]
    chips: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReadElementArgs {
    element: String,
}

/// Exactly one of the two.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddPictureArgs {
    /// SVG text the Designer drew.
    svg: Option<String>,
    /// A picture attached to, or made in, this hidden session.
    attachment_id: Option<String>,
}

#[cfg(test)]
pub(crate) const ARGUMENT_TYPES: &[webagent_abilities::tool_arguments::ArgumentType] = &[
    webagent_abilities::argument_type!("designer_propose", ProposeArgs),
    webagent_abilities::argument_type!("designer_read_element", ReadElementArgs),
    webagent_abilities::argument_type!("designer_add_picture", AddPictureArgs),
];

pub(crate) fn owns(name: &str) -> bool {
    TOOLS.contains(&name)
}

fn refused(message: &str) -> Value {
    json!({"status": "denied", "output": message})
}

/// Runs a Designer tool for the run's own person. The designed agent comes from the hidden session the designer route
/// made, never from the arguments, and the caller must still manage it at this moment.
pub(crate) async fn execute(
    app: &App,
    sid: &str,
    rid: &str,
    generation: &str,
    pending_id: &str,
    name: &str,
    args: &Value,
) -> anyhow::Result<Value> {
    let run = app.run(rid).await?;
    let pending =
        webagent_engine::runtime::batch::dispatched_call(&run, pending_id).unwrap_or(Value::Null);
    if run["session_id"] != sid
        || run["generation"] != generation
        || run["status"] != "running"
        || pending["name"] != name
        || pending["state"] != "executing"
    {
        return Err(tools::failure::before_effect(
            tools::failure::recheck_refused("Designer execution authority unavailable"),
        ));
    }
    let Some(session) = app.store.get(&key("session", sid)).await? else {
        return Ok(refused("Session not found"));
    };
    let Some(target) = session["designer_target"]
        .as_str()
        .filter(|_| session["designer_hidden"] == true)
    else {
        return Ok(refused("This tool works only from the Chat designer"));
    };
    let user = app.store.current_user_id().to_owned();
    let manages = app
        .store
        .agent_authority(&user, target)
        .await
        .is_ok_and(|r| r["can_manage"] == true);
    if !manages {
        return Ok(refused("You do not manage this agent"));
    }
    if name == "designer_add_picture" {
        let call = digest(&json!(["picture", sid, rid, pending_id]));
        return add_picture(app, sid, target, args, &call).await;
    }
    let store = admin_agent_view(app, target)
        .await
        .map_err(|error| anyhow::anyhow!(error.1))?
        .store;
    let saved = webagent_chat::agent_config::read(
        &store.agent_pool,
        &store,
        target,
        webagent_chat::agent_config::WEB_DOCUMENT,
    )
    .await?;
    let base = webagent_webapp::web_config::load_live()?.base;
    match name {
        "designer_read_element" => {
            let Ok(args) = serde_json::from_value::<ReadElementArgs>(args.clone()) else {
                return Ok(refused("Invalid arguments"));
            };
            Ok(read_element(&base, &saved["overlay"], &args.element))
        }
        _ => {
            let Ok(args) = serde_json::from_value::<ProposeArgs>(args.clone()) else {
                return Ok(refused("Invalid arguments"));
            };
            let removes = match check_proposal(&base, &saved["overlay"], &args) {
                Ok(removes) => removes,
                Err(message) => return Ok(refused(&message)),
            };
            let summary = args.summary.trim();
            let now = crate::now() as i64;
            let id = proposal_key(sid);
            let mut state = app.store.module_state(&id).await?;
            let revision = state["revision"].as_u64().unwrap_or(0);
            state["state"] = proposal_record(
                &digest(&json!([sid, rid, pending_id])),
                rid,
                &session["designer_element"],
                &user,
                target,
                sid,
                &args.patch,
                summary,
                &json!(args.chips),
                &json!(removes),
                now,
            );
            app.store.module_cas(&id, revision, &state).await?;
            Ok(
                json!({"status": "success", "output": {"proposed": true, "removes": removes, "delivery": "the person's open Chat designer, unsaved draft"}}),
            )
        }
    }
}

/// What [`may_generate`] answers.
#[derive(Debug, PartialEq)]
pub(crate) enum PaidPicture {
    /// Not limited here: an ordinary chat (its own rules hold), or someone who manages the Designer.
    Allowed,
    /// Allowed, and the request counts: write [`picture_record`] for this Designer with it.
    Counted(String),
    /// Not now, and why.
    Refused(String),
}

/// Whether this session may ask the paid image generator now. The Designer's owner pays, and a hidden
/// session runs without asking, so there a person who does not manage the Designer has a number of requests per rolling
/// 24 hours and 7 days (`config/system/designer.json`), over all their agents and chats.
pub(crate) async fn may_generate(app: &App, sid: &str) -> anyhow::Result<PaidPicture> {
    may_generate_within(
        app,
        sid,
        webagent_configuration::designer::member_pictures(),
        crate::now() as i64,
    )
    .await
}

async fn may_generate_within(
    app: &App,
    sid: &str,
    [day, week]: [u32; 2],
    now: i64,
) -> anyhow::Result<PaidPicture> {
    let Some(session) = app.store.get(&key("session", sid)).await? else {
        return Ok(PaidPicture::Refused("This chat is gone".into()));
    };
    if session["designer_hidden"] != true {
        return Ok(PaidPicture::Allowed);
    }
    let user = app.store.current_user_id().to_owned();
    let designer = session["agent_id"].as_str().unwrap_or_default();
    if app
        .store
        .agent_authority(&user, designer)
        .await
        .is_ok_and(|r| r["can_manage"] == true)
    {
        return Ok(PaidPicture::Allowed);
    }
    if day == 0 || week == 0 {
        return Ok(PaidPicture::Refused(
            "Generated pictures are switched off here; draw an SVG instead".into(),
        ));
    }
    let counter = picture_counter(designer);
    let mut full: Option<(i64, String)> = None;
    for (limit, span, label) in [(day, 86_400, "24 hours"), (week, 7 * 86_400, "7 days")] {
        // The oldest of the last `limit` requests is the one whose place frees up next.
        let oldest = super::agent_members::nth_newest_turn(&app.store, &counter, limit).await?;
        let Some(free_at) = oldest.map(|at| at + span).filter(|at| *at > now) else {
            continue;
        };
        if full.as_ref().is_none_or(|(at, _)| free_at > *at) {
            full = Some((free_at, format!("{limit} per {label}")));
        }
    }
    Ok(match full {
        None => PaidPicture::Counted(designer.to_owned()),
        Some((free_at, limit)) => PaidPicture::Refused(format!(
            "This person's limit of generated pictures is reached ({limit}). The next one is possible in about {}. \
             Tell them, and offer to draw an SVG instead",
            wait(free_at - now)
        )),
    })
}

/// Whether this is a hidden Designer session. Its pictures become part of a look, so they are asked for as small files.
pub(crate) async fn is_hidden(app: &App, sid: &str) -> anyhow::Result<bool> {
    let session = app.store.get(&key("session", sid)).await?;
    Ok(session.is_some_and(|session| session["designer_hidden"] == true))
}

/// A wait in whole hours, or days from two days on, rounded up.
fn wait(seconds: i64) -> String {
    let hours = (seconds + 3_599) / 3_600;
    match hours {
        ..=1 => "1 hour".into(),
        2..=47 => format!("{hours} hours"),
        _ => format!("{} days", (hours + 23) / 24),
    }
}

/// Paid pictures are counted like messages, under a name no agent id can have.
fn picture_counter(designer: &str) -> String {
    format!("picture/{designer}")
}

/// The record that counts one paid request for its person. It is not part of the chat, so erasing the chat gives
/// nothing back.
pub(crate) fn picture_record(designer: &str, request: &str) -> (String, Value) {
    super::agent_members::turn_record(&picture_counter(designer), request)
}

/// Deletes this person's records of paid requests that no limit looks at any more.
pub(crate) async fn forget_old_pictures(app: &App, designer: &str) -> anyhow::Result<()> {
    super::agent_members::forget_old_turns(&app.store, &picture_counter(designer)).await
}

/// Keeps a picture with the designed agent, so a proposal can name it. Nothing shows it until the person saves.
async fn add_picture(
    app: &App,
    sid: &str,
    target: &str,
    args: &Value,
    call: &str,
) -> anyhow::Result<Value> {
    use crate::chat_images::NewPicture;
    let picture = match serde_json::from_value::<AddPictureArgs>(args.clone()) {
        Ok(AddPictureArgs {
            svg: Some(svg),
            attachment_id: None,
        }) => NewPicture::Svg(svg),
        Ok(AddPictureArgs {
            svg: None,
            attachment_id: Some(id),
        }) => NewPicture::AttachmentId(id),
        _ => return Ok(refused("Send exactly one of svg or attachment_id")),
    };
    match crate::chat_images::add_made(app, target, sid, picture, call).await {
        Ok(kept) => Ok(json!({"status": "success", "output": {
            "src": kept["src"], "media_type": kept["media_type"], "bytes": kept["bytes"],
            "next": "Name src in designer_propose; nothing shows the picture before that."}})),
        Err(error) if error.0.is_client_error() => Ok(refused(&error.1)),
        Err(error) => Err(anyhow::anyhow!(error.1)),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The example answers the page's test serves (`crates/modules/chat/src/designer-answers.json`).
    fn answers() -> Value {
        serde_json::from_str(include_str!("../../src/designer-answers.json")).unwrap()
    }

    fn keys(value: &Value) -> Vec<String> {
        let mut keys: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        keys
    }

    #[tokio::test]
    async fn the_examples_are_what_the_routes_answer() {
        let examples = answers();
        let refusal = |name: &str| &examples["refusals"][name];
        assert_eq!(
            status_for(&json!({"_role": "member"}), true),
            examples["status"]
        );
        let ApiError(status, message) = absent();
        assert_eq!(
            (status.as_u16(), message.as_str()),
            (404, refusal("unassigned")["message"].as_str().unwrap())
        );
        let record = proposal_record(
            "p",
            "r",
            &json!("e"),
            "u",
            "t",
            "s",
            &json!({}),
            "x",
            &json!([]),
            &json!([]),
            0,
        );
        assert_eq!(
            keys(&record),
            keys(&examples["proposal"]),
            "the proposal the page reads"
        );

        let (_root, app) = crate::runtime_tests::fixture().await;
        let me = json!({"_user_id": app.store.current_user_id()});
        let made = create_with(&app, &me, "shared_default", &body("shared_default"))
            .await
            .unwrap()
            .0;
        assert_eq!(
            keys(&made),
            keys(&examples["session_made"]),
            "the made session"
        );
        let sid = made["id"].as_str().unwrap().to_owned();
        let stored = app.store.get(&key("session", &sid)).await.unwrap().unwrap();
        assert!(
            projection(&app, &sid, &stored).await.is_null(),
            "no proposal yet: the snapshot has no key"
        );
        let gone = crate::api::chat::send_message(
            app.clone(),
            crate::uuid(),
            json!({"text": "hi", "client_message_id": crate::uuid()}),
        )
        .await
        .unwrap_err();
        assert_eq!(gone.0.as_u16(), refusal("session_gone")["status"]);
        assert_eq!(gone.1, refusal("session_gone")["message"]);
    }

    #[test]
    fn the_page_is_told_only_whether_the_ask_tab_is_offered() {
        let member = json!({"_role": "member"});
        let guest = json!({"_role": "guest"});
        assert_eq!(
            status_for(&member, true),
            json!({"available": true, "matcher": true, "unlock_seconds": 15})
        );
        assert_eq!(
            status_for(&member, false)["available"],
            false,
            "no Designer chosen: no Ask tab"
        );
        assert_eq!(
            status_for(&guest, true)["available"],
            false,
            "guests never get it"
        );
    }

    #[test]
    fn the_matcher_is_offered_to_managers_and_members_but_never_guests() {
        for role in ["user", "member"] {
            let person = json!({"_role": role});
            assert_eq!(
                status_for(&person, false)["matcher"],
                true,
                "{role}, Designer off"
            );
            assert_eq!(
                status_for(&person, true)["matcher"],
                true,
                "{role}, Designer on"
            );
        }
        let guest = json!({"_role": "guest"});
        assert_eq!(status_for(&guest, true)["matcher"], false);
        assert_eq!(status_for(&guest, false)["matcher"], false);
    }

    fn propose(patch: Value) -> ProposeArgs {
        ProposeArgs {
            patch,
            summary: "Send button is blue".into(),
            chips: vec!["Darker".into()],
        }
    }

    #[test]
    fn only_designer_sessions_reach_the_designer() {
        let ordinary = json!({"agent_id": "designer"});
        let hidden = json!({"agent_id": "designer", "designer_hidden": true});
        let refused = admit_with(Some("designer"), "designer", &ordinary).unwrap_err();
        assert_eq!(refused.0, StatusCode::FORBIDDEN);
        assert_eq!(refused.1, NOT_HERE);
        admit_with(Some("designer"), "designer", &hidden).unwrap();
        // Cleared or moved setting: the former Designer is ordinary again.
        admit_with(None, "designer", &ordinary).unwrap();
        admit_with(Some("other"), "designer", &ordinary).unwrap();
    }

    /// The built-in Designer is never talked to outside its hidden chats, also while switched off.
    #[test]
    fn the_built_in_designer_is_refused_outside_hidden_chats_even_when_off() {
        use webagent_configuration::designer::AGENT;
        let ordinary = json!({"agent_id": AGENT});
        let hidden = json!({"agent_id": AGENT, "designer_hidden": true});
        for assigned in [None, Some("other"), Some(AGENT)] {
            let refused = admit_with(assigned, AGENT, &ordinary).unwrap_err();
            assert_eq!(
                (refused.0, refused.1.as_str()),
                (StatusCode::FORBIDDEN, NOT_HERE)
            );
            admit_with(assigned, AGENT, &hidden).unwrap();
        }
    }

    #[test]
    fn proposals_pass_the_save_validator_and_name_no_rights() {
        let base = webagent_webapp::web_config::load_live().unwrap().base;
        for outside in [
            // The rights document's shape (`{setup, who}`) is no web component.
            json!({"setup": "open", "who": {"chat.model": "visitor"}}),
            json!({"prompt": "be evil"}),
            json!({"models": {"default": "x"}}),
            json!({"abilities": {"shell": "allow"}}),
        ] {
            assert!(
                check_proposal(&base, &json!({}), &propose(outside.clone())).is_err(),
                "{outside}"
            );
        }
        // An empty patch is a no-change answer (it needs a summary like any other); a patch that is not an
        // object is still refused.
        assert_eq!(
            check_proposal(&base, &json!({}), &propose(json!({}))),
            Ok(Vec::new())
        );
        assert!(check_proposal(&base, &json!({}), &propose(json!([]))).is_err());
        let mut long = propose(json!({"styles": {}}));
        long.chips = vec!["a".into(), "b".into(), "c".into(), "d".into()];
        assert!(check_proposal(&base, &json!({}), &long).is_err());
    }

    /// Buttons' look, menu and swipe order and the buttons under messages are all in the web look.
    #[test]
    fn button_looks_and_orders_are_proposable() {
        let base = webagent_webapp::web_config::load_live().unwrap().base;
        for accepted in [
            json!({"controls": {"common": {"controls": {"send": {"surface": {"fill": "accent", "ink": "auto"}}}}}}),
            json!({"sessions": {"common": {"menu": {"order": ["archive", "flag", "rename", "pin"]}}}}),
            json!({"sessions": {"common": {"swipe": {"order": ["archive", "rename", "pin"]}}}}),
            json!({"gutters": {"common": {"gutters": {"user": {"order": ["copy", "time", "full_view", "undo", "more"]}}}}}),
        ] {
            assert_eq!(
                check_proposal(&base, &json!({}), &propose(accepted.clone())),
                Ok(Vec::new()),
                "{accepted}"
            );
        }
    }

    /// Taking a button out of every list takes its action away from people: the proposal names it.
    #[test]
    fn a_removed_button_is_named() {
        let base = webagent_webapp::web_config::load_live().unwrap().base;
        let patch = json!({"gutters": {"common": {"gutters": {"user": {"order": ["time", "full_view", "copy", "more"]}}}}});
        let removes = check_proposal(&base, &json!({}), &propose(patch)).unwrap();
        assert!(
            removes.iter().any(|control| control.ends_with(".undo")),
            "{removes:?}"
        );
    }

    #[test]
    fn a_designer_with_other_tools_is_refused() {
        let listing = json!([{"tools": [
            {"name": "designer_propose", "effective": {"permission": "auto"}},
            {"name": "load_skill"},
            {"name": "shell", "effective": {"permission": "off"}},
            {"name": "manage_agent_chat_config", "effective": {"permission": "auto"}}
        ]}]);
        assert_eq!(
            beyond_allowed(&listing),
            vec!["manage_agent_chat_config".to_owned()]
        );
    }

    #[tokio::test]
    async fn proposals_reach_only_their_own_person_and_expire() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::uuid();
        let hidden = json!({"id": sid, "designer_hidden": true});
        let id = proposal_key(&sid);
        let now = crate::now() as i64;
        let write = |actor: &str, expires: i64| json!({"revision": 0, "state": {"proposal_id": "p", "actor_id": actor, "expires_at": expires}});
        let me = app.store.current_user_id().to_owned();
        app.store
            .module_cas(&id, 0, &write(&me, now + 300))
            .await
            .unwrap();
        assert_eq!(projection(&app, &sid, &hidden).await["proposal_id"], "p");
        assert!(
            projection(&app, &sid, &json!({"id": sid})).await.is_null(),
            "ordinary sessions carry none"
        );
        app.store
            .module_cas(&id, 1, &write("someone-else", now + 300))
            .await
            .unwrap();
        assert!(
            projection(&app, &sid, &hidden).await.is_null(),
            "another person's page gets nothing"
        );
        app.store
            .module_cas(&id, 2, &write(&me, now - 1))
            .await
            .unwrap();
        assert!(projection(&app, &sid, &hidden).await.is_null(), "expired");
    }

    #[test]
    fn only_the_designer_route_starts_designer_sessions_and_lists_hide_it() {
        assert!(refuses_session(Some("designer"), "designer", false));
        assert!(!refuses_session(Some("designer"), "designer", true));
        assert!(!refuses_session(Some("designer"), "other", false));
        assert!(!refuses_session(None, "designer", false));
        assert!(!listed(Some("designer"), "designer", false));
        assert!(
            listed(Some("designer"), "designer", true),
            "its owner and administrators see it"
        );
        assert!(listed(Some("designer"), "other", false));
        assert!(listed(None, "designer", false));
    }

    fn body(target: &str) -> DesignerSessionBody {
        DesignerSessionBody {
            target_agent: target.into(),
            element: "composer".into(),
            task: DesignerTask::Element,
        }
    }

    /// A session as another, ordinary account.
    async fn member(app: &App, name: &str) -> App {
        let account = app
            .store
            .create_user_account(name, "fixture-only-password-hash")
            .await
            .unwrap();
        let mut scoped = app.clone();
        scoped.store = app
            .store
            .for_user(account["user_id"].as_str().unwrap())
            .await
            .unwrap();
        scoped
    }

    async fn hidden_ids(app: &App) -> Vec<String> {
        app.store
            .session_facts()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|s| s.has(webagent_storage::revisions::FLAG_HIDDEN))
            .filter(|s| s.status.as_deref() != Some("deleted"))
            .map(|s| s.id)
            .collect()
    }

    #[tokio::test]
    async fn the_route_refuses_guests_and_agents_the_caller_does_not_manage() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let me = json!({"_user_id": app.store.current_user_id()});
        let guest = json!({"_user_id": app.store.current_user_id(), "_role": "guest"});
        let refused = create_with(&app, &guest, "shared_default", &body("shared_default"))
            .await
            .unwrap_err();
        assert_eq!(refused.0, StatusCode::NOT_FOUND);
        let refused = create_with(&app, &me, "shared_default", &body("agent-nobody"))
            .await
            .unwrap_err();
        assert_eq!(refused.0, StatusCode::NOT_FOUND);
        // Another person's agent: a member does not manage the administrator's agent.
        let other = member(&app, "designerforeign").await;
        let them = json!({"_user_id": other.store.current_user_id()});
        let refused = create_with(&other, &them, "shared_default", &body("shared_default"))
            .await
            .unwrap_err();
        assert_eq!(refused.0, StatusCode::NOT_FOUND);
        assert!(
            hidden_ids(&app).await.is_empty() && hidden_ids(&other).await.is_empty(),
            "nothing was made"
        );
    }

    #[tokio::test]
    async fn a_made_session_is_hidden_private_due_and_replaces_an_unused_one() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let me = json!({"_user_id": app.store.current_user_id()});
        let first = create_with(&app, &me, "shared_default", &body("shared_default"))
            .await
            .unwrap()
            .0;
        let sid = first["id"].as_str().unwrap().to_owned();
        let stored = app.store.get(&key("session", &sid)).await.unwrap().unwrap();
        assert_eq!(stored["designer_hidden"], true);
        assert_eq!(stored["designer_target"], "shared_default");
        assert_eq!(stored["conversation_privacy"], "private");
        let rows = due::all(&app.store.app_pool).await.unwrap();
        assert!(rows.iter().any(
            |(user, kind, _)| user == app.store.current_user_id() && kind == due::HIDDEN_EXPIRY
        ));
        // Never listed, never in search, not in its agent's session tree.
        let list = app
            .store
            .ordered_visible_sessions_status(false)
            .await
            .unwrap();
        assert!(list.iter().all(|row| row["id"] != sid.as_str()));
        let mut tx = app.store.pool.begin().await.unwrap();
        app.store
            .insert_chat(&mut tx, &sid, "r1", "user", &json!("zebra stripes"))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        use webagent_chat_host_storage::SessionSearch;
        let found = app
            .store
            .search_private_sessions_scoped("zebra", "active", 20, None, None)
            .await
            .unwrap();
        assert!(!found.to_string().contains(&sid), "{found}");
        // That message makes it used, so the next ones leave it in place. Unused ones made in the last
        // SPARE_SECONDS are spared (a first message may still be on its way to each), up to SPARED_UNUSED.
        let request = body("shared_default");
        let make = || create_with(&app, &me, "shared_default", &request);
        let id = |made: &Value| made["id"].as_str().unwrap().to_owned();
        let sorted = |mut ids: Vec<String>| {
            ids.sort();
            ids
        };
        let mut recent = Vec::new();
        // The one just made is kept beside the cap of others, so the cap plus one exist; one more makes the oldest go.
        for _ in 0..webagent_store_host::session::SPARED_UNUSED + 2 {
            recent.push(id(&make().await.unwrap().0));
        }
        let mut expected = vec![sid.clone()];
        expected.extend(recent[1..].iter().cloned());
        assert_eq!(
            sorted(hidden_ids(&app).await),
            sorted(expected),
            "the oldest recent one goes once SPARED_UNUSED newer ones exist"
        );
        // A message to a spared session is still accepted (the Designer must have only its own tools, as at create).
        only_own_tools(&app).await;
        let sent = crate::api::chat::send_message(
            app.clone(),
            recent[1].clone(),
            json!({"text": "darker", "client_message_id": crate::uuid()}),
        )
        .await;
        assert!(sent.is_ok(), "{:?}", sent.err().map(|e| e.1));
        assert_eq!(
            app.store
                .erase_unused_hidden_sessions(i64::MAX, "")
                .await
                .unwrap(),
            webagent_store_host::session::SPARED_UNUSED,
            "with no age left every unused one goes; the one with a message stays"
        );
        let second = make().await.unwrap().0;
        // A stale writer cannot turn it into an ordinary chat.
        let sid = second["id"].as_str().unwrap();
        let mut stale = app.store.get(&key("session", sid)).await.unwrap().unwrap();
        for field in ["designer_hidden", "designer_target", "designer_element"] {
            stale.as_object_mut().unwrap().remove(field);
        }
        stale["conversation_privacy"] = json!("operator_reviewable");
        app.store.put(&key("session", sid), &stale).await.unwrap();
        let kept = app.store.get(&key("session", sid)).await.unwrap().unwrap();
        assert_eq!(kept["designer_hidden"], true);
        assert_eq!(kept["designer_target"], "shared_default");
        assert_eq!(kept["conversation_privacy"], "private");
    }

    #[tokio::test]
    async fn sessions_made_in_one_second_go_oldest_first_and_the_new_one_stays() {
        use webagent_store_host::session::{DESIGNER_ORDER, SPARED_UNUSED};
        let (_root, app) = crate::runtime_tests::fixture().await;
        let me = json!({"_user_id": app.store.current_user_id()});
        let request = body("shared_default");
        let mut ids = Vec::new();
        for _ in 0..=SPARED_UNUSED {
            let made = create_with(&app, &me, "shared_default", &request)
                .await
                .unwrap()
                .0;
            ids.push(made["id"].as_str().unwrap().to_owned());
        }
        assert_eq!(hidden_ids(&app).await.len(), SPARED_UNUSED + 1);
        // All in one second. The record without the field (oldest by order) has a middle id, and the others are
        // ranked against their id order, so neither the id order nor the order the facts come in can pass for it.
        ids.sort();
        let oldest = ids[2].clone();
        let second = crate::now() as i64;
        for (rank, sid) in ids.iter().rev().enumerate() {
            let mut record = app.store.get(&key("session", sid)).await.unwrap().unwrap();
            record["created_at"] = json!(second);
            // Activity never precedes creation (a record made in the second before would be refused).
            record["last_active_at"] = json!(second);
            if *sid == oldest {
                record.as_object_mut().unwrap().remove(DESIGNER_ORDER);
            } else {
                record[DESIGNER_ORDER] = json!(second * 1000 + rank as i64 + 1);
            }
            app.store.put(&key("session", sid), &record).await.unwrap();
        }
        let erase = |keep: String| {
            let app = app.clone();
            async move {
                app.store
                    .erase_unused_hidden_sessions(second - 10, &keep)
                    .await
                    .unwrap()
            }
        };
        assert_eq!(
            erase(oldest.clone()).await,
            0,
            "the one just made stays even when it sorts oldest"
        );
        assert_eq!(erase(String::new()).await, 1);
        let mut left = hidden_ids(&app).await;
        left.sort();
        let kept: Vec<String> = ids.iter().filter(|sid| **sid != oldest).cloned().collect();
        assert_eq!(
            left, kept,
            "the oldest by order went, not one an id order would pick"
        );
    }

    #[tokio::test]
    async fn the_pass_erases_inactive_accounts_and_one_failure_stops_no_other() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let me = json!({"_user_id": app.store.current_user_id()});
        let made = create_with(&app, &me, "shared_default", &body("shared_default"))
            .await
            .unwrap()
            .0;
        let sid = made["id"].as_str().unwrap().to_owned();
        app.store
            .module_cas(
                &proposal_key(&sid),
                0,
                &json!({"revision": 0, "state": {"proposal_id": "p"}}),
            )
            .await
            .unwrap();
        // An account that cannot be opened sorts first and fails every visit.
        due::set(
            &app.store.app_pool,
            "no-such-account",
            due::HIDDEN_EXPIRY,
            Some(1),
        )
        .await
        .unwrap();
        let later = crate::now() + 86_401;
        assert_eq!(
            expire_due(&app, later).await.unwrap(),
            1,
            "the good account was still visited"
        );
        assert!(
            app.store
                .get(&key("session", &sid))
                .await
                .unwrap()
                .is_none(),
            "erased without any activity"
        );
        assert_eq!(
            app.store.module_state(&proposal_key(&sid)).await.unwrap()["revision"],
            0,
            "its proposal went with it"
        );
        let rows = due::all(&app.store.app_pool).await.unwrap();
        assert!(
            rows.iter()
                .any(|(user, kind, _)| user == "no-such-account" && kind == due::HIDDEN_EXPIRY),
            "the failed account keeps its row and is retried"
        );
        assert!(!rows.iter().any(
            |(user, kind, _)| user == app.store.current_user_id() && kind == due::HIDDEN_EXPIRY
        ));
    }

    #[tokio::test]
    async fn the_tools_refuse_outside_hidden_sessions_and_on_agents_no_longer_managed() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let run = |sid: &str, rid: &str, pid: &str| {
            json!({"id": rid, "session_id": sid, "generation": "g", "status": "running", "agent_id": "shared_default",
                "pending": {"id": pid, "action_pending_id": pid, "name": "designer_read_element", "state": "executing"}})
        };
        let args = json!({"element": "composer"});
        for (sid, session) in [
            (
                "s-plain",
                json!({"id": "s-plain", "agent_id": "shared_default", "status": "active"}),
            ),
            (
                "s-foreign",
                json!({"id": "s-foreign", "agent_id": "shared_default", "status": "active",
                "designer_hidden": true, "designer_target": "agent-nobody"}),
            ),
        ] {
            app.store.put(&key("session", sid), &session).await.unwrap();
            let rid = format!("r-{sid}");
            app.store
                .put(&format!("run:{rid}"), &run(sid, &rid, "p1"))
                .await
                .unwrap();
            let out = execute(&app, sid, &rid, "g", "p1", "designer_read_element", &args)
                .await
                .unwrap();
            assert_eq!(out["status"], "denied", "{sid}: {out}");
        }
        app.store
            .put(
                &key("session", "s-ok"),
                &json!({"id": "s-ok", "agent_id": "shared_default", "status": "active",
                "designer_hidden": true, "designer_target": "shared_default"}),
            )
            .await
            .unwrap();
        app.store
            .put("run:r-ok", &run("s-ok", "r-ok", "p1"))
            .await
            .unwrap();
        let out = execute(
            &app,
            "s-ok",
            "r-ok",
            "g",
            "p1",
            "designer_read_element",
            &args,
        )
        .await
        .unwrap();
        assert_eq!(out["status"], "success", "{out}");
        assert!(
            out["output"]["allowed"]
                .as_array()
                .is_some_and(|a| !a.is_empty()),
            "allowed values come along"
        );
        let unknown = execute(
            &app,
            "s-ok",
            "r-ok",
            "g",
            "p1",
            "designer_read_element",
            &json!({"element": "nope"}),
        )
        .await
        .unwrap();
        assert_eq!(unknown["status"], "denied");
        assert!(unknown["output"]["elements"]
            .as_array()
            .is_some_and(|a| !a.is_empty()));
    }

    /// Members have 3 paid pictures in 24 hours and 9 in 7 days; whoever manages the Designer, and ordinary chats, none.
    #[tokio::test]
    async fn members_have_a_number_of_paid_pictures() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let member = member(&app, "pays-nothing").await;
        for (sid, hidden) in [("s-hidden", true), ("s-ordinary", false)] {
            let session = json!({"id": sid, "agent_id": "shared_default", "designer_hidden": hidden,
                    "designer_target": "shared_default"});
            for someone in [&app, &member] {
                someone
                    .store
                    .put(&key("session", sid), &session)
                    .await
                    .unwrap();
            }
        }
        let (hour, day, now) = (3_600, 86_400, 1_800_000_000);
        let ask = |who: App, sid: &'static str, limits, at| async move {
            may_generate_within(&who, sid, limits, at).await.unwrap()
        };
        let asked = |at: i64| {
            let store = member.store.clone();
            async move {
                let key = format!("turn:picture/shared_default:{at:012}:r{at}");
                store.put(&key, &json!(at)).await.unwrap();
            }
        };
        let refused = |answer: PaidPicture| match answer {
            PaidPicture::Refused(why) => why,
            other => panic!("not refused: {other:?}"),
        };
        let counted = PaidPicture::Counted("shared_default".into());
        assert_eq!(ask(member.clone(), "s-hidden", [3, 9], now).await, counted);
        for n in 0..3 {
            asked(now - 2 * hour + n).await;
        }
        let why = refused(ask(member.clone(), "s-hidden", [3, 9], now).await);
        assert!(
            why.contains("3 per 24 hours") && why.contains("22 hours"),
            "{why}"
        );
        // The first place frees exactly 24 hours after its request.
        let free = now - 2 * hour + day;
        refused(ask(member.clone(), "s-hidden", [3, 9], free - 1).await);
        assert_eq!(ask(member.clone(), "s-hidden", [3, 9], free).await, counted);
        // Nine in the week hold although the day is free.
        for n in 0..6 {
            asked(now - 3 * day + n).await;
        }
        let why = refused(ask(member.clone(), "s-hidden", [3, 9], now + 2 * day).await);
        assert!(why.contains("9 per 7 days"), "{why}");
        assert_eq!(
            ask(member.clone(), "s-hidden", [3, 9], now + 4 * day).await,
            counted
        );
        refused(ask(member.clone(), "s-hidden", [0, 9], now + 30 * day).await);
        for (who, sid) in [(&app, "s-hidden"), (&member, "s-ordinary")] {
            assert_eq!(
                ask(who.clone(), sid, [0, 0], now).await,
                PaidPicture::Allowed
            );
        }
        refused(ask(member.clone(), "s-gone", [3, 9], now).await);
        // The record a request writes is the one that is counted.
        let (key, _) = picture_record("shared_default", "r");
        assert!(key.starts_with("turn:picture/shared_default:"), "{key}");
        // The shared agent is a real one, but not the member's to give pictures to.
        let run = json!({"id": "r", "session_id": "s-hidden", "generation": "g", "status": "running",
            "agent_id": "shared_default", "pending": {"id": "p1", "action_pending_id": "p1",
            "name": "designer_add_picture", "state": "executing"}});
        member.store.put("run:r", &run).await.unwrap();
        let args = json!({"svg": "<svg viewBox='0 0 4 4'><path d='M0 0h4'/></svg>"});
        let out = execute(
            &member,
            "s-hidden",
            "r",
            "g",
            "p1",
            "designer_add_picture",
            &args,
        )
        .await
        .unwrap();
        assert_eq!(out["output"], "You do not manage this agent", "{out}");
    }

    /// A picture goes only to the session's own agent, from this session only, and a lost management right stops it.
    #[tokio::test]
    async fn pictures_come_from_this_session_and_go_to_its_agent() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let me = app.store.current_user_id().to_owned();
        let session = |sid: &str, target: &str| {
            json!({"id": sid, "agent_id": "shared_default", "status": "active", "designer_hidden": true,
                "designer_target": target})
        };
        for (sid, target) in [("s-mine", "shared_default"), ("s-lost", "agent-nobody")] {
            let run = json!({"id": format!("r-{sid}"), "session_id": sid, "generation": "g", "status": "running",
                "agent_id": "shared_default", "pending": {"id": "p1", "action_pending_id": "p1",
                "name": "designer_add_picture", "state": "executing"}});
            app.store
                .put(&key("session", sid), &session(sid, target))
                .await
                .unwrap();
            app.store.put(&format!("run:r-{sid}"), &run).await.unwrap();
        }
        let call = |sid: &'static str, args: Value| {
            let app = app.clone();
            async move {
                let rid = format!("r-{sid}");
                execute(&app, sid, &rid, "g", "p1", "designer_add_picture", &args)
                    .await
                    .unwrap()
            }
        };
        let svg = json!({"svg": "<svg viewBox='0 0 4 4'><path d='M0 0h4'/></svg>"});
        assert_eq!(call("s-lost", svg.clone()).await["status"], "denied");
        // Pictures of another of the person's chats, and someone else's, are not this session's.
        for (id, sid, uploader) in [
            (
                "0b9e3c5a-7d1f-4e2a-8c6b-0d9f1a3e5c7b",
                "s-other",
                me.as_str(),
            ),
            ("1b9e3c5a-7d1f-4e2a-8c6b-0d9f1a3e5c7b", "s-mine", "someone"),
        ] {
            let record =
                json!({"id": id, "session_id": sid, "uploader_id": uploader, "run_id": "r"});
            app.store
                .put(&webagent_files::attachment_key(id), &record)
                .await
                .unwrap();
            let out = call("s-mine", json!({"attachment_id": id})).await;
            assert_eq!(out["status"], "denied", "{out}");
            assert_eq!(out["output"], "No attachment with this id in this chat");
        }
        for wrong in [
            json!({}),
            json!({"svg": svg["svg"], "attachment_id": "x"}),
            json!({"svg": svg["svg"], "agent": "agent-nobody"}),
            json!({"svg": "<svg onload='x()'></svg>"}),
        ] {
            assert_eq!(
                call("s-mine", wrong.clone()).await["status"],
                "denied",
                "{wrong}"
            );
        }
        let kept = call("s-mine", svg.clone()).await;
        assert_eq!(kept["status"], "success", "{kept}");
        let src = kept["output"]["src"].as_str().unwrap().to_owned();
        assert!(src.starts_with("/chat-images/shared_default/"), "{src}");
        assert_eq!(call("s-mine", svg).await["output"]["src"], src, "a repeat");
        // A picture uploaded in this session, as the image generator leaves one: kept, not yet sent.
        let id = uuid::Uuid::new_v4().to_string();
        let png = json!({"client_upload_id": id, "name": "logo.png", "media_type": "image/png",
            "data": "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="});
        crate::api::uploads::upload(State(app.clone()), Path("s-mine".into()), Json(png))
            .await
            .unwrap();
        // The same call id names the same file, so this second picture takes a call of its own.
        let made = add_picture(
            &app,
            "s-mine",
            "shared_default",
            &json!({"attachment_id": id}),
            &"c".repeat(64),
        )
        .await
        .unwrap();
        assert_eq!(made["output"]["media_type"], "image/png", "{made}");
        // The look takes the link, as the website button's art.
        let base = webagent_webapp::web_config::load_live().unwrap().base;
        let patch = json!({"widget.launcher": {"common": {"launcher": {"art": [{"src": src}]}}}});
        assert!(check_proposal(&base, &json!({}), &propose(patch)).is_ok());
    }

    /// The real Abilities page handler, read as the Designer's owner: an agent with other tools on is caught for
    /// the log. Through the real create and message routes, as a Free member: a Designer with one more tool on
    /// still makes a session and takes its message, and that session's access decides the extra tool Off.
    #[tokio::test]
    async fn a_hidden_session_leaves_out_tools_beyond_the_designers_own() {
        use webagent_access_host_storage::AccessPolicyStore;
        let (_root, app) = crate::runtime_tests::fixture().await;
        let (other, identity, mine) = member_with_agent(&app, "designerroute").await;
        let only_own = |extra: Option<&str>| {
            let mut tools = json!({"*": "off"});
            for name in TOOLS
                .iter()
                .chain(ALSO_ALLOWED.iter())
                .copied()
                .chain(extra)
            {
                tools[name] = json!("auto");
            }
            tools
        };
        let set = |tools: Value| {
            let app = app.clone();
            async move {
                let revision = app
                    .store
                    .agent_tool_permissions("shared_default")
                    .await
                    .unwrap()["revision"]
                    .as_u64()
                    .unwrap_or(0);
                app.store
                    .set_agent_permissions("shared_default", revision, json!({}), tools)
                    .await
                    .unwrap();
            }
        };
        set(only_own(None)).await;
        assert_eq!(
            tools_beyond(&other, "shared_default").await.unwrap(),
            Vec::<String>::new()
        );
        let made = create_for(
            &other,
            &identity,
            Some("shared_default".into()),
            &body(&mine),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(made["agent_id"], "shared_default", "{made}");
        set(only_own(Some("file_read"))).await;
        assert_eq!(
            tools_beyond(&other, "shared_default").await.unwrap(),
            vec!["file_read".to_owned()]
        );
        let again = create_for(
            &other,
            &identity,
            Some("shared_default".into()),
            &body(&mine),
        )
        .await;
        assert!(again.is_ok(), "{:?}", again.err().map(|e| e.1));
        let sid = made["id"].as_str().unwrap().to_owned();
        let message = || json!({"text": "warmer", "client_message_id": crate::uuid()});
        let sent = crate::api::chat::send_message(other.clone(), sid.clone(), message()).await;
        assert!(sent.is_ok(), "{:?}", sent.err().map(|e| e.1));
        let user = identity["_user_id"].as_str().unwrap();
        let access = crate::shared_chat::live_access(&other.store, user, &sid, "shared_default")
            .await
            .unwrap();
        assert_eq!(
            access.only_tools,
            Some(crate::access::authority::DESIGNER_RUN_TOOLS)
        );
        assert_eq!(
            access.tool_decision("file_read", true, true).permission,
            crate::access::Permission::Off
        );
        let unassigned = create_for(&other, &identity, None, &body(&mine))
            .await
            .unwrap_err();
        assert_eq!(unassigned.0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_tool_the_owner_turns_off_after_a_level_grant_reaches_no_member_run() {
        use webagent_access_host_storage::AccessPolicyStore;
        use webagent_accounts_host::AccountsStore;
        let (_root, app) = crate::runtime_tests::fixture().await;
        let user = app
            .store
            .create_user_account("levelorder", "x".repeat(24).as_str())
            .await
            .unwrap();
        let id = user["user_id"].as_str().unwrap();
        app.store
            .update_account_access(id, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        app.store
            .set_agent_membership(id, "shared_default", crate::access::Relationship::Member, 0)
            .await
            .unwrap();
        // A tool this member's level really grants: the first from the agent's listing that is not off for them.
        let listing = crate::api::ability_admin::read(
            State(admin_agent_view(&app, "shared_default").await.unwrap()),
            Extension(json!({"_user_id": app.store.current_user_id()})),
            Path("shared_default".to_owned()),
        )
        .await
        .unwrap();
        let decide = |tool: String, ability: String| {
            let app = app.clone();
            let id = id.to_owned();
            async move {
                app.store
                    .live_access(&id, "shared_default")
                    .await
                    .unwrap()
                    .tool_decision_for_abilities(&tool, &[ability], true, true)
            }
        };
        let mut granted = None;
        for ability in listing.0["abilities"].as_array().unwrap() {
            for tool in ability["tools"].as_array().into_iter().flatten() {
                let (Some(name), Some(owner)) = (tool["name"].as_str(), ability["id"].as_str())
                else {
                    continue;
                };
                if granted.is_none()
                    && decide(name.into(), owner.into()).await.permission
                        != crate::access::Permission::Off
                {
                    granted = Some((name.to_owned(), owner.to_owned()));
                }
            }
        }
        let (tool, ability) = granted.expect("the member level grants some tool");
        // The levels grant it explicitly too; then the owner turns it off for the agent.
        crate::runtime_tests::set_tool_permission(&app, &tool, crate::access::Permission::Auto)
            .await;
        assert_ne!(
            decide(tool.clone(), ability.clone()).await.permission,
            crate::access::Permission::Off
        );
        let revision = app
            .store
            .agent_tool_permissions("shared_default")
            .await
            .unwrap()["revision"]
            .as_u64()
            .unwrap_or(0);
        app.store
            .set_agent_permissions(
                "shared_default",
                revision,
                json!({}),
                Value::Object([(tool.clone(), json!("off"))].into_iter().collect()),
            )
            .await
            .unwrap();
        let after = decide(tool.clone(), ability).await;
        assert_eq!(
            after.permission,
            crate::access::Permission::Off,
            "{:?}",
            after.reason
        );
    }

    #[tokio::test]
    async fn tools_beyond_reads_the_real_listing() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let beyond = tools_beyond(&app, "shared_default").await.unwrap();
        assert!(
            !beyond.is_empty(),
            "the default agent has many other tools on"
        );
        assert!(beyond.iter().all(|name| !TOOLS.contains(&name.as_str())));
    }

    #[test]
    fn a_request_without_a_task_is_for_the_element_and_an_unknown_one_is_refused() {
        let read = |extra: Value| {
            let mut body = json!({"target_agent": "a", "element": "composer"});
            body.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            serde_json::from_value::<DesignerSessionBody>(body).map(|body| body.task)
        };
        assert_eq!(read(json!({})).unwrap(), DesignerTask::Element);
        assert_eq!(
            read(json!({"task": "picture"})).unwrap(),
            DesignerTask::Picture
        );
        for unknown in [json!("auto"), json!("look"), json!(""), json!(null)] {
            assert!(read(json!({"task": unknown})).is_err(), "{unknown}");
        }
    }

    /// The task's mode holds through a member's message, who may not choose modes, and brings no tool; without that
    /// mode the Designer's default one is used.
    #[tokio::test]
    async fn a_task_gets_its_mode_and_no_other_tools() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        only_own_tools(&app).await;
        let (member, identity, mine) = member_with_agent(&app, "designermodes").await;
        let start = |task: DesignerTask| {
            let (member, identity, mut body) = (member.clone(), identity.clone(), body(&mine));
            body.task = task;
            async move {
                let made = create_with(&member, &identity, "shared_default", &body)
                    .await
                    .unwrap()
                    .0;
                made["id"].as_str().unwrap().to_owned()
            }
        };
        let mode_of = |sid: String| {
            let member = member.clone();
            async move { crate::session_mode(&member, &sid).await.unwrap()["execution_mode"].clone() }
        };
        let default = super::super::chat_sessions::default_mode(&app, "shared_default")
            .await
            .unwrap()["id"]
            .clone();
        assert_eq!(mode_of(start(DesignerTask::Picture).await).await, default);
        let before = tools_beyond(&app, "shared_default").await.unwrap();

        save_modes(&app, &["element", "picture"]).await;
        assert_eq!(mode_of(start(DesignerTask::Element).await).await, "element");
        let sid = start(DesignerTask::Picture).await;
        assert_eq!(mode_of(sid.clone()).await, "picture");
        assert_eq!(tools_beyond(&app, "shared_default").await.unwrap(), before);
        assert!(before.is_empty(), "{before:?}");
        // Tools set to ask run here in the task's mode, because nobody could answer; a tool that is off stays off.
        // The same mode in an ordinary chat still asks.
        let ordinary = crate::runtime_tests::conversation(&member).await;
        member
            .store
            .put(
                &key("session_mode", &ordinary),
                &json!({"execution_mode": "picture", "revision": 1}),
            )
            .await
            .unwrap();
        // Image generation is off on an agent until its Abilities page turns it on.
        for id in ["operator", "member"] {
            use webagent_access_host_storage::CapabilityStore;
            let levels = app.store.capability_levels("shared_default").await.unwrap();
            let mut level = levels.levels[id].clone();
            level.ability_exposure.insert(
                "image_generation".into(),
                webagent_access::capabilities::Exposure::OnRequest,
            );
            app.store
                .save_capability_level("shared_default", level, levels.revision)
                .await
                .unwrap();
        }
        for (saved, hidden, asked) in [("ask", "Auto", "Ask"), ("off", "Off", "Off")] {
            set_tool(&app, "generate_image", saved).await;
            for (chat, expected) in [(&sid, hidden), (&ordinary, asked)] {
                assert_eq!(decision(&member, chat).await, expected, "{saved} {chat}");
            }
        }
        set_tool(&app, "generate_image", "auto").await;
        // The member may not choose modes, so an ordinary chat goes back to the default mode with their message.
        let body = json!({"patch": {"who": {"chat.mode": "operator"}}, "expected_revision": 0});
        crate::chat_config::patch(
            Extension(app.clone()),
            Path(("shared_default".into(), "controls".into())),
            Json(serde_json::from_value(body).unwrap()),
        )
        .await
        .map_err(|error| error.1)
        .unwrap();
        let held = crate::chat_config::held_by(&member, &sid, "shared_default")
            .await
            .unwrap();
        assert!(!held.allows(webagent_chat::controls::Action::Mode));
        for (chat, expected) in [(sid, json!("picture")), (ordinary, default)] {
            crate::api::chat::send_message(
                member.clone(),
                chat.clone(),
                json!({"text": "a croissant", "client_message_id": crate::uuid()}),
            )
            .await
            .map_err(|error| error.1)
            .unwrap();
            assert_eq!(mode_of(chat).await, expected);
        }
    }

    /// Gives the default agent these custom modes.
    async fn save_modes(app: &App, ids: &[&str]) {
        let view = app.store.for_agent("shared_default").await.unwrap();
        let blob: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
            .bind("shared_default")
            .fetch_one(&view.agent_pool)
            .await
            .unwrap();
        let mut metadata = view.unseal_agent(&blob).unwrap();
        metadata["execution_modes"] = ids
            .iter()
            .map(|id| json!({"id": id, "label": id, "description": "", "prompt": "Do it."}))
            .collect();
        sqlx::query("UPDATE agents SET metadata=? WHERE id=?")
            .bind(view.seal_agent(&metadata).unwrap())
            .bind("shared_default")
            .execute(&view.agent_pool)
            .await
            .unwrap();
    }

    /// The engine's decision on `generate_image` in this chat, its mode applied.
    async fn decision(app: &App, sid: &str) -> String {
        let access = app
            .store
            .live_access(app.store.current_user_id(), "shared_default")
            .await
            .unwrap();
        let engine = app.engine();
        let (_, visibility, state) = engine.ability_controls(sid).await.unwrap();
        let loaded = json!(["image_generation"]);
        let mode = engine.session_mode(sid).await.unwrap();
        let decision = engine
            .live_tool_decision(&access, "generate_image", &visibility, &state, &loaded)
            .for_execution_mode(&mode);
        format!("{:?}", decision.permission)
    }

    /// Leaves the default agent only the Designer's own tools, so its hidden sessions take messages.
    async fn only_own_tools(app: &App) {
        set_tool(app, "generate_image", "auto").await;
    }

    /// The Designer's own tools, with this one saved as `permission`.
    async fn set_tool(app: &App, tool: &str, permission: &str) {
        use webagent_access_host_storage::AccessPolicyStore;
        let mut tools = json!({"*": "off"});
        for name in TOOLS.iter().chain(ALSO_ALLOWED.iter()) {
            tools[*name] = json!("auto");
        }
        tools[tool] = json!(permission);
        let revision = app
            .store
            .agent_tool_permissions("shared_default")
            .await
            .unwrap()["revision"]
            .as_u64()
            .unwrap_or(0);
        app.store
            .set_agent_permissions("shared_default", revision, json!({}), tools)
            .await
            .unwrap();
    }

    /// A member with an agent of their own, and their identity.
    async fn member_with_agent(app: &App, name: &str) -> (App, Value, String) {
        member_on_tier_with_agent(app, name, "free").await
    }

    /// [`member_with_agent`] on `tier`.
    async fn member_on_tier_with_agent(app: &App, name: &str, tier: &str) -> (App, Value, String) {
        // An active member (a new account starts pending, and an inactive account cannot create agents).
        let user = crate::plus_tier_moved_tests::member(app, name, tier).await;
        let mut scoped = app.clone();
        scoped.store = app.store.for_user(&user).await.unwrap();
        let identity = json!({"_user_id": user});
        let Json(created) = crate::agents_api::create_agent(
            State(app.clone()),
            Extension(identity.clone()),
            Json(
                serde_json::from_value(
                    json!({"client_request_id": format!("{name}-agent"), "name": "Designed agent"}),
                )
                .unwrap(),
            ),
        )
        .await
        .unwrap();
        (scoped, identity, created["id"].as_str().unwrap().to_owned())
    }

    /// Offers the default agent's test model to the built-in Designer as well (none ships in code).
    async fn offer_test_model(app: &App) {
        use crate::model_selection::ModelSelectionStoreExt;
        use webagent_configuration::designer::AGENT;
        let mut catalog = app.store.model_catalog_of("admin").await.unwrap();
        let mut roster = catalog.agent_models["shared_default"].clone();
        roster.agent_id = AGENT.into();
        catalog.agent_models.insert(AGENT.into(), roster);
        for entry in catalog.entries.values_mut() {
            entry.allowed_agents.insert(AGENT.into());
        }
        for connection in catalog.connections.values_mut() {
            connection.allowed_agents.insert(AGENT.into());
        }
        app.store
            .save_model_catalog(&catalog, catalog.revision)
            .await
            .unwrap();
    }

    /// A member's real hidden session with the Designer (`shared_default`) for an agent of their own, which they manage.
    pub(crate) async fn member_session(app: &App, name: &str) -> (App, String, String) {
        let (scoped, identity, mine) = member_with_agent(app, name).await;
        let made = create_with(&scoped, &identity, "shared_default", &body(&mine))
            .await
            .unwrap()
            .0;
        (scoped, made["id"].as_str().unwrap().to_owned(), mine)
    }

    /// The built-in Designer: made once at start and kept as changed; someone it does not admit
    /// gets their own hidden chat at its Member level (30 a day), never an ordinary chat.
    #[tokio::test]
    async fn the_built_in_designer_lets_a_person_in_at_its_member_level_only() {
        // Members use the Designer here: its audience is everyone (the default is administrators).
        let _everyone = webagent_configuration::designer::audience_for_test(
            webagent_configuration::designer::Audience::Everyone,
        );
        use crate::agent_storage::AgentStorageStoreExt;
        use webagent_access_host_storage::{AccessPolicyStore, CapabilityStore};
        use webagent_configuration::designer::AGENT;
        let (_root, app) = crate::runtime_tests::fixture().await;
        // Two starts at once on a data folder without it make one agent, and both succeed.
        let (one, two) = tokio::join!(
            app.store.ensure_designer_agent(),
            app.store.ensure_designer_agent()
        );
        one.unwrap();
        two.unwrap();
        let owners: Vec<String> =
            sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
                .bind(AGENT)
                .fetch_all(&app.store.app_pool)
                .await
                .unwrap();
        assert_eq!(owners.len(), 1);
        // A changed setting survives the next start.
        let levels = app.store.capability_levels(AGENT).await.unwrap();
        let mut member = levels.levels["member"].clone();
        member.weekly_turns = Some(91);
        app.store
            .save_capability_level(AGENT, member, levels.revision)
            .await
            .unwrap();
        app.store.ensure_designer_agent().await.unwrap();
        let levels = app.store.capability_levels(AGENT).await.unwrap();
        assert_eq!(levels.levels["member"].weekly_turns, Some(91));
        assert_eq!(levels.levels["member"].daily_turns, Some(30));
        let (other, identity, mine) = member_with_agent(&app, "builtindesigner").await;
        let user = identity["_user_id"].as_str().unwrap();
        // Not a member of the Designer: ordinary access refuses, the Designer's own grant admits.
        assert!(!other
            .store
            .live_access(user, AGENT)
            .await
            .unwrap()
            .admitted());
        let access = other
            .store
            .designer_member_access(user, AGENT)
            .await
            .unwrap();
        assert!(access.admitted());
        assert_eq!(access.relationship, crate::access::Relationship::Member);
        assert_eq!(access.capability_level.id, "member");
        assert!(!access.agent_administrator);
        let made = create_with(&other, &identity, AGENT, &body(&mine))
            .await
            .unwrap()
            .0;
        assert_eq!(made["agent_id"], AGENT);
        // No ordinary chat with it, on or off.
        assert!(refuses_session(None, AGENT, false));
        assert!(!refuses_session(None, AGENT, true));
        assert!(!listed(None, AGENT, false));
        // Its 31st message in a day is refused before anything is made.
        let at = crate::now();
        for n in 0..30 {
            other
                .store
                .put(&format!("turn:{AGENT}:{at:012}:m{n}"), &json!(at))
                .await
                .unwrap();
        }
        let refused = create_with(&other, &identity, AGENT, &body(&mine))
            .await
            .unwrap_err();
        assert_eq!(refused.0, StatusCode::FORBIDDEN, "{}", refused.1);
    }

    /// The Designer's `audience`: under everyone a Free and a Plus member each get their own hidden
    /// chat; switched to administrators, the same chats stop answering (their access, a new chat and
    /// a message are all refused) while the administrator keeps it; with no audience of this test's
    /// own (the setting as the app reads it, which is missing or administrators) members stay out.
    #[tokio::test]
    async fn the_designer_audience_decides_who_is_let_in() {
        use crate::agent_storage::AgentStorageStoreExt;
        use webagent_configuration::designer::{audience_for_test, Audience, AGENT};
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.ensure_designer_agent().await.unwrap();
        crate::plus_tier_moved_tests::add_tier(&app, "plus").await;
        let mut members = Vec::new();
        let everyone = audience_for_test(Audience::Everyone);
        for (name, tier) in [("audiencefree", "free"), ("audienceplus", "plus")] {
            let (other, identity, mine) = member_on_tier_with_agent(&app, name, tier).await;
            let user = identity["_user_id"].as_str().unwrap().to_owned();
            assert!(
                other
                    .store
                    .designer_member_access(&user, AGENT)
                    .await
                    .unwrap()
                    .admitted(),
                "{tier}: everyone lets the member in"
            );
            let made = create_with(&other, &identity, AGENT, &body(&mine))
                .await
                .unwrap_or_else(|error| panic!("{tier}: {}", error.1))
                .0;
            let sid = made["id"].as_str().unwrap().to_owned();
            members.push((tier, other, identity, mine, user, sid));
        }
        drop(everyone);
        let administrators = audience_for_test(Audience::Administrators);
        for (tier, other, identity, mine, user, sid) in &members {
            let access = other
                .store
                .designer_member_access(user, AGENT)
                .await
                .unwrap();
            assert!(!access.admitted(), "{tier}: administrators only");
            assert_eq!(access.relationship, crate::access::Relationship::Revoked);
            let refused = create_with(other, identity, AGENT, &body(mine))
                .await
                .unwrap_err();
            assert_eq!(
                (refused.0, refused.1.as_str()),
                (StatusCode::NOT_FOUND, "Designer unavailable"),
                "{tier}: a new chat is refused as absent"
            );
            // Their existing hidden chat stops answering, before any run.
            let chat = crate::shared_chat::live_access(&other.store, user, sid, AGENT)
                .await
                .unwrap();
            assert!(!chat.admitted(), "{tier}");
            let sent = crate::api::chat::send_message(
                other.clone(),
                sid.clone(),
                json!({"text": "darker", "client_message_id": crate::uuid()}),
            )
            .await;
            assert_eq!(
                sent.err().map(|e| e.0),
                Some(StatusCode::FORBIDDEN),
                "{tier}"
            );
            assert!(
                !other
                    .store
                    .slot_access(user, sid, AGENT)
                    .await
                    .unwrap()
                    .admitted(),
                "{tier}: no run slot either"
            );
        }
        // The administrator still uses it.
        let admin = app.store.current_user_id().to_owned();
        assert!(app
            .store
            .designer_member_access(&admin, AGENT)
            .await
            .unwrap()
            .admitted());
        let me = json!({"_user_id": admin});
        create_with(&app, &me, AGENT, &body("shared_default"))
            .await
            .unwrap_or_else(|error| panic!("administrator: {}", error.1));
        drop(administrators);
        // No audience of the test's own: what the app reads, never everyone.
        assert_eq!(
            webagent_configuration::designer::audience(),
            Audience::Administrators
        );
        let (tier, other, identity, mine, user, _) = &members[0];
        assert!(
            !other
                .store
                .designer_member_access(user, AGENT)
                .await
                .unwrap()
                .admitted(),
            "{tier}"
        );
        assert!(create_with(other, identity, AGENT, &body(mine))
            .await
            .is_err());
    }

    /// The built-in Designer's Member level also holds 90 messages in 7 days: with 90 counted over the week and only
    /// 29 of them in the last 24 hours (so the daily 30 is not what refuses), the next one is refused by the weekly
    /// limit; with 89 it is let in.
    #[tokio::test]
    async fn the_designers_91st_message_in_a_week_is_refused() {
        // Members use the Designer here: its audience is everyone (the default is administrators).
        let _everyone = webagent_configuration::designer::audience_for_test(
            webagent_configuration::designer::Audience::Everyone,
        );
        use crate::agent_storage::AgentStorageStoreExt;
        use webagent_configuration::designer::AGENT;
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.ensure_designer_agent().await.unwrap();
        let at = crate::now();
        // `counted` messages: 29 in the last hour, the rest spread over two to six days ago.
        let counted = |member: App, counted: u64| async move {
            for n in 0..counted {
                let when = if n < 29 {
                    at - 60 * n
                } else {
                    at - 2 * 86_400 - (n - 29) * 5_000
                };
                member
                    .store
                    .put(&format!("turn:{AGENT}:{when:012}:m{n}"), &json!(when))
                    .await
                    .unwrap();
            }
        };
        let (allowed, identity, mine) = member_with_agent(&app, "designerweek89").await;
        counted(allowed.clone(), 89).await;
        create_with(&allowed, &identity, AGENT, &body(&mine))
            .await
            .expect("the 90th message in 7 days is still let in");
        let (refused, identity, mine) = member_with_agent(&app, "designerweek90").await;
        counted(refused.clone(), 90).await;
        let error = create_with(&refused, &identity, AGENT, &body(&mine))
            .await
            .unwrap_err();
        assert_eq!(error.0, StatusCode::FORBIDDEN, "{}", error.1);
        assert!(
            error.1.contains("90 messages per 7 days"),
            "the weekly limit refuses: {}",
            error.1
        );
        assert!(hidden_ids(&refused).await.is_empty(), "no session was made");
    }

    /// A start whose Designer cannot be made goes on: the failure is logged and nothing else changes. The next
    /// start that can make it does, and a start that finds it running asks nothing more of the directory.
    #[tokio::test]
    async fn a_start_goes_on_when_the_designer_cannot_be_made() {
        use crate::agent_storage::AgentStorageStoreExt;
        use webagent_configuration::designer::AGENT;
        let (_root, app) = crate::runtime_tests::fixture().await;
        // No platform owner to give it to: creation fails.
        sqlx::query("DELETE FROM agent_directory WHERE id='shared_default'")
            .execute(&app.store.app_pool)
            .await
            .unwrap();
        assert!(!start_designer_agent(&app.store).await);
        assert!(hidden_ids(&app).await.is_empty());
        app.store.ensure_default_agent_directory().await.unwrap();
        assert!(start_designer_agent(&app.store).await);
        // The start's own directory pass accepts the Designer's row as any other agent's.
        let root = app.store.root.clone();
        app.store.migrate_agent_storage(&root).await.unwrap();
        assert!(start_designer_agent(&app.store).await);
    }

    /// With the switch off, an existing hidden Designer chat gets an ordinary refusal, not an
    /// error, and the erase and expiry passes still remove it.
    #[tokio::test]
    async fn switched_off_hidden_chats_are_refused_plainly_and_still_erased() {
        // Members use the Designer here: its audience is everyone (the default is administrators).
        let _everyone = webagent_configuration::designer::audience_for_test(
            webagent_configuration::designer::Audience::Everyone,
        );
        use crate::agent_storage::AgentStorageStoreExt;
        use webagent_access_host_storage::AccessPolicyStore;
        use webagent_configuration::designer::AGENT;
        // The live file may say on (the app's own setting): this test needs it off.
        let _off = webagent_configuration::designer::switched_for_test(false);
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.ensure_designer_agent().await.unwrap();
        let (other, identity, mine) = member_with_agent(&app, "offdesigner").await;
        let user = identity["_user_id"].as_str().unwrap().to_owned();
        let made = create_with(&other, &identity, AGENT, &body(&mine))
            .await
            .unwrap()
            .0;
        let sid = made["id"].as_str().unwrap().to_owned();
        let access = crate::shared_chat::live_access(&other.store, &user, &sid, AGENT)
            .await
            .unwrap();
        assert!(!access.admitted());
        assert!(!other
            .store
            .live_access(&user, AGENT)
            .await
            .unwrap()
            .admitted());
        // A message into it is refused, before any run.
        let sent = crate::api::chat::send_message(
            other.clone(),
            sid.clone(),
            json!({"text": "darker", "client_message_id": crate::uuid()}),
        )
        .await;
        assert_eq!(sent.err().map(|e| e.0), Some(StatusCode::FORBIDDEN));
        assert_eq!(expire_due(&other, crate::now() + 86_401).await.unwrap(), 1);
        assert!(hidden_ids(&other).await.is_empty(), "erased while off");
    }

    /// A run of the Designer that a daily limit paused and that has only the owner's own model the
    /// next day ends: no balance opens that model, so nothing tries it again.
    #[tokio::test]
    async fn a_limited_designer_run_without_a_catalog_model_ends() {
        use crate::agent_storage::AgentStorageStoreExt;
        use webagent_configuration::designer::{audience_for_test, switched_for_test};
        use webagent_configuration::designer::{Audience, AGENT};
        use webagent_engine::due::{passed, set, LIMIT_RESUME};
        let _everyone = audience_for_test(Audience::Everyone);
        let _on = switched_for_test(true);
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.ensure_designer_agent().await.unwrap();
        offer_test_model(&app).await;
        let (other, identity, mine) = member_with_agent(&app, "designerlimited").await;
        let user = identity["_user_id"].as_str().unwrap();
        let made = create_with(&other, &identity, AGENT, &body(&mine)).await;
        let sid = made.unwrap().0["id"].as_str().unwrap().to_owned();
        let scoped = crate::shared_chat::scope(other.clone(), &sid).await;
        let id = crate::runtime_tests::queued(&scoped.unwrap(), &sid).await;
        let mut run = other.run(&id).await.unwrap();
        run["status"] = json!("paused");
        run["error"] = json!("Daily usage limit reached: it resets at 00:00 UTC.");
        other.save_override(&mut run).await.unwrap();
        // From now on the person is charged, and their catalog models may run.
        let pool = &app.store.app_pool;
        sqlx::query("UPDATE billing_link SET switched_on=1,first_connected_at=1,state='charging'")
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO billing_catalog_access VALUES(?,1,'none',1)")
            .bind(user)
            .execute(pool)
            .await
            .unwrap();
        let at = crate::now();
        set(pool, user, LIMIT_RESUME, Some(at)).await.unwrap();
        let resumed = crate::access_jobs::resume_limited_runs(&app, at).await;
        assert_eq!(resumed.unwrap(), 0);
        let run = other.run(&id).await.unwrap();
        assert!(
            matches!(run["status"].as_str(), Some("failed" | "stopped")),
            "{run}"
        );
        assert_eq!(run["catalog_refusal"]["reason"], "AdminsOnly");
        assert!(run["balance_wait"].is_null());
        let due = passed(pool, LIMIT_RESUME, u64::MAX / 2).await.unwrap();
        assert!(due.is_empty(), "nothing tries it again");
    }

    /// Every hidden Designer chat's run and message review name the person who writes, for a member
    /// and for an administrator: that person pays, and a review without one is refused.
    #[tokio::test]
    async fn a_designer_run_and_its_review_name_the_person() {
        use crate::agent_storage::AgentStorageStoreExt;
        use webagent_configuration::designer::{
            audience_for_test, switched_for_test, Audience, AGENT,
        };
        let _everyone = audience_for_test(Audience::Everyone);
        let _on = switched_for_test(true);
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.ensure_designer_agent().await.unwrap();
        offer_test_model(&app).await;
        let (member, identity, mine) = member_with_agent(&app, "payingdesigner").await;
        let admin = json!({"_user_id": app.store.current_user_id()});
        for reviewed in [false, true] {
            let store = app.store.for_agent(AGENT).await.unwrap();
            let raw: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
                .bind(AGENT)
                .fetch_one(&store.agent_pool)
                .await
                .unwrap();
            let mut metadata = store.unseal(&raw).unwrap();
            metadata["manager_incoming_message_revision"] = json!(1 + u64::from(reviewed));
            metadata["manager_incoming_message"] =
                json!({"enabled": reviewed, "criteria": "Only looks.", "review_staff": true});
            sqlx::query("UPDATE agents SET metadata=? WHERE id=?")
                .bind(store.seal_agent(&metadata).unwrap())
                .bind(AGENT)
                .execute(&store.agent_pool)
                .await
                .unwrap();
            for (caller, identity, target) in [
                (&member, &identity, mine.as_str()),
                (&app, &admin, "shared_default"),
            ] {
                let made = create_for(caller, identity, Some(AGENT.into()), &body(target))
                    .await
                    .unwrap()
                    .0;
                let sid = made["id"].as_str().unwrap().to_owned();
                let scoped = crate::shared_chat::scope(caller.clone(), &sid)
                    .await
                    .unwrap();
                let sent = crate::api::chat::send_message(
                    scoped.clone(),
                    sid.clone(),
                    json!({"text": "darker", "client_message_id": crate::uuid()}),
                )
                .await
                .unwrap_or_else(|error| panic!("{identity} {reviewed}: {}", error.1))
                .1
                 .0;
                let run = if reviewed {
                    let id = sent["review_id"].as_str().unwrap();
                    let key = format!("manager_review:{id}");
                    scoped.store.get(&key).await.unwrap().unwrap()["run"].clone()
                } else {
                    scoped.run(sent["run_id"].as_str().unwrap()).await.unwrap()
                };
                assert_eq!(run["agent_id"], AGENT);
                assert_eq!(
                    run["requester_user_id"], identity["_user_id"],
                    "reviewed: {reviewed}"
                );
                if !reviewed {
                    crate::api::session_stop::stop(
                        State(scoped.clone()),
                        Path(sid.clone()),
                        Json(json!({"client_request_id": crate::uuid()})),
                    )
                    .await
                    .unwrap();
                }
            }
        }
    }

    /// Switched on, a person with no membership of the Designer goes through every gate of their
    /// own hidden chat: it is made and scoped to them, a first message makes a run at its Member
    /// level, a second waits and the queue's own access lets it through, and the chat can be read
    /// and stopped. The switch and the model are this test's own.
    #[tokio::test]
    async fn switched_on_a_non_member_passes_every_gate_of_their_hidden_chat() {
        // Members use the Designer here: its audience is everyone (the default is administrators).
        let _everyone = webagent_configuration::designer::audience_for_test(
            webagent_configuration::designer::Audience::Everyone,
        );
        use crate::agent_storage::AgentStorageStoreExt;
        use webagent_configuration::designer::{switched_for_test, AGENT};
        let _on = switched_for_test(true);
        assert!(webagent_configuration::designer::enabled());
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.ensure_designer_agent().await.unwrap();
        let (other, identity, mine) = member_with_agent(&app, "ondesigner").await;
        let user = identity["_user_id"].as_str().unwrap().to_owned();
        // The tool listing `create_for` reads first, from the ordinary member's own scoped store: it must work
        // there (before the fix, an error in it was the person's 404, with no log line).
        assert!(
            tools_beyond(&other, AGENT).await.is_ok(),
            "the listing reads from a member's store"
        );
        let made = create_for(&other, &identity, Some(AGENT.into()), &body(&mine))
            .await
            .unwrap()
            .0;
        let sid = made["id"].as_str().unwrap().to_owned();
        // The scope every session route takes first, then the run's own access.
        let scoped = crate::shared_chat::scope(other.clone(), &sid)
            .await
            .unwrap();
        let access = crate::shared_chat::live_access(&other.store, &user, &sid, AGENT)
            .await
            .unwrap();
        assert!(access.admitted());
        assert_eq!(access.capability_level.id, "member");
        offer_test_model(&app).await;
        let send = |text: &'static str| {
            let (scoped, sid) = (scoped.clone(), sid.clone());
            async move {
                let sent = crate::api::chat::send_message(
                    scoped,
                    sid,
                    json!({"text": text, "client_message_id": crate::uuid()}),
                )
                .await;
                sent.unwrap_or_else(|error| panic!("{text}: {}", error.1))
                    .1
                     .0
            }
        };
        // The first message is admitted at the Member level with a run; the second waits behind it.
        let first = send("darker").await;
        assert!(first["run_id"].is_string(), "{first}");
        let second = send("and rounder").await;
        assert!(second["run_id"].is_null(), "{second}");
        // The queue starts that next run with the chat's own access, which lets the person in.
        let queued = crate::followup_queue::queue_access(&scoped, &sid, AGENT)
            .await
            .unwrap();
        assert!(queued.admitted());
        assert_eq!(queued.capability_level.id, "member");
        // A model lane started during their run (pictures, voice) pins against the chat's own
        // access even when the app carries no chat (the loop's tools call it so).
        let mut bare = scoped.clone();
        bare.chat_access = None;
        let lane = bare
            .engine()
            .lane_run(&sid, crate::model_selection::ModelRole::Standard)
            .await;
        assert!(lane.is_ok(), "a lane for the Designer chat was refused");
        let Json(shown) = crate::api::snapshot(State(scoped.clone()), Path(sid.clone()))
            .await
            .unwrap();
        assert!(shown["runs"].is_array(), "{shown}");
        crate::api::session_stop::stop(
            State(scoped.clone()),
            Path(sid.clone()),
            Json(json!({"client_request_id": crate::uuid()})),
        )
        .await
        .unwrap();
    }

    /// A non-member's run slots count at the Designer's Member level in their own hidden chat
    /// (`slot_access`): one run at a time across their Designer chats, the next one taken once the
    /// first has ended. Someone else's hidden chat and the switch off count at plain access.
    #[tokio::test]
    async fn a_non_members_designer_runs_go_one_at_a_time() {
        // Members use the Designer here: its audience is everyone (the default is administrators).
        let _everyone = webagent_configuration::designer::audience_for_test(
            webagent_configuration::designer::Audience::Everyone,
        );
        use webagent_configuration::designer::{switched_for_test, AGENT};
        let on = switched_for_test(true);
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.ensure_designer_agent().await.unwrap();
        let (other, identity, mine) = member_with_agent(&app, "slotdesigner").await;
        let user = identity["_user_id"].as_str().unwrap().to_owned();
        let mut chats = Vec::new();
        for element in ["composer", "bubble.user"] {
            let mut request = body(&mine);
            request.element = element.into();
            let made = create_for(&other, &identity, Some(AGENT.into()), &request)
                .await
                .unwrap()
                .0;
            chats.push(made["id"].as_str().unwrap().to_owned());
        }
        assert_ne!(chats[0], chats[1]);
        let level = other
            .store
            .slot_access(&user, &chats[0], AGENT)
            .await
            .unwrap();
        assert_eq!(level.capability_level.id, "member");
        assert_eq!(level.agent_limits.runs_at_once, Some(1));
        // Someone else's hidden chat counts at the plain access a non-member has.
        let (stranger, stranger_identity, _) = member_with_agent(&app, "slotstranger").await;
        let theirs = stranger_identity["_user_id"].as_str().unwrap().to_owned();
        let plain = stranger
            .store
            .slot_access(&theirs, &chats[0], AGENT)
            .await
            .unwrap();
        assert!(!plain.admitted());
        let run = |rid: &str, sid: &str| {
            json!({"id":rid,"session_id":sid,"agent_id":AGENT,"requester_user_id":user,
                "status":"queued","generation":"","input":[]})
        };
        other
            .store
            .reserve_requester_run(&run("designer-first", &chats[0]))
            .await
            .unwrap();
        let second = run("designer-second", &chats[1]);
        let refused = other
            .store
            .reserve_requester_run(&second)
            .await
            .unwrap_err();
        assert!(refused.to_string().contains("run limit"), "{refused}");
        let mut ended = run("designer-first", &chats[0]);
        ended["status"] = json!("completed");
        other.store.put("run:designer-first", &ended).await.unwrap();
        other.store.reconcile_requester_slots().await.unwrap();
        other.store.reserve_requester_run(&second).await.unwrap();
        // Switched off, the chat counts at plain access: the non-member is not admitted.
        drop(on);
        let _off = switched_for_test(false);
        let off = other
            .store
            .slot_access(&user, &chats[1], AGENT)
            .await
            .unwrap();
        assert!(!off.admitted());
    }

    /// Someone the Designer's owner took off it is not let back in through a hidden chat.
    #[tokio::test]
    async fn someone_taken_off_the_designer_stays_refused() {
        // Members use the Designer here: its audience is everyone (the default is administrators).
        let _everyone = webagent_configuration::designer::audience_for_test(
            webagent_configuration::designer::Audience::Everyone,
        );
        use crate::agent_storage::AgentStorageStoreExt;
        use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore};
        use webagent_configuration::designer::AGENT;
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.ensure_designer_agent().await.unwrap();
        let (other, identity, mine) = member_with_agent(&app, "removeddesigner").await;
        let user = identity["_user_id"].as_str().unwrap();
        let member = app
            .store
            .set_agent_membership(user, AGENT, crate::access::Relationship::Member, 0)
            .await
            .unwrap();
        app.store
            .set_agent_membership(
                user,
                AGENT,
                crate::access::Relationship::Revoked,
                member["revision"].as_u64().unwrap(),
            )
            .await
            .unwrap();
        let access = other
            .store
            .designer_member_access(user, AGENT)
            .await
            .unwrap();
        assert!(!access.admitted());
        assert_eq!(access.relationship, crate::access::Relationship::Revoked);
        assert!(create_with(&other, &identity, AGENT, &body(&mine))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn a_member_at_their_chat_limit_still_opens_a_designer_chat_and_no_ordinary_one() {
        // Members use the Designer here: its audience is everyone (the default is administrators).
        let _everyone = webagent_configuration::designer::audience_for_test(
            webagent_configuration::designer::Audience::Everyone,
        );
        use crate::agent_storage::AgentStorageStoreExt;
        use webagent_configuration::designer::AGENT;
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.ensure_designer_agent().await.unwrap();
        let (other, identity, mine) = member_with_agent(&app, "designerfull").await;
        // A small Free chat limit, so the fill below is short.
        let mut free = app.store.entitlement_tier("free").await.unwrap().unwrap();
        let revision = free.revision;
        free.max_sessions = 3;
        app.store
            .save_entitlement_tier(free, revision)
            .await
            .unwrap();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let ordinary = || {
            let n = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            super::super::chat_sessions::create_session(
                State(other.clone()),
                // Named, so each is a new chat (an unnamed one reuses the blank draft).
                Json(
                    json!({"agent_id": mine, "client_request_id": format!("full-{n}"), "title": format!("Chat {n}")}),
                ),
            )
        };
        // Fill the Free member's chat limit with ordinary chats.
        let mut made = 0;
        let refused = loop {
            match ordinary().await {
                Ok(_) => made += 1,
                Err(error) => break error,
            }
            assert!(made <= 3, "the Free chat limit was never reached");
        };
        assert_eq!(refused.0, StatusCode::CONFLICT, "{}", refused.1);
        assert_eq!(refused.1, "Session limit reached");
        let counted = other.store.live_session_count().await.unwrap();
        assert_eq!(counted, made);
        assert_eq!(made, 3, "the member's own Free limit applied");
        // The Designer chat is still made, and it is not counted.
        let opened = create_with(&other, &identity, AGENT, &body(&mine))
            .await
            .unwrap()
            .0;
        assert_eq!(opened["agent_id"], AGENT);
        assert_eq!(hidden_ids(&other).await.len(), 1);
        assert_eq!(other.store.live_session_count().await.unwrap(), counted);
        // An ordinary chat stays refused.
        assert_eq!(ordinary().await.unwrap_err().1, "Session limit reached");
    }

    #[tokio::test]
    async fn over_the_limit_nothing_is_made() {
        use webagent_access_host_storage::CapabilityStore;
        let (_root, app) = crate::runtime_tests::fixture().await;
        let (other, identity, mine) = member_with_agent(&app, "designerlimited").await;
        let levels = app.store.capability_levels("shared_default").await.unwrap();
        let mut level = levels.levels["member"].clone();
        level.daily_turns = Some(1);
        app.store
            .save_capability_level("shared_default", level, levels.revision)
            .await
            .unwrap();
        let at = crate::now();
        other
            .store
            .put(&format!("turn:shared_default:{at:012}:m1"), &json!(at))
            .await
            .unwrap();
        let refused = create_with(&other, &identity, "shared_default", &body(&mine))
            .await
            .unwrap_err();
        assert_eq!(refused.0, StatusCode::FORBIDDEN, "{}", refused.1);
        let example = &answers()["refusals"]["over_limit"];
        assert_eq!(example["status"], 403);
        assert!(
            refused
                .1
                .starts_with(example["message_starts"].as_str().unwrap()),
            "{}",
            refused.1
        );
        assert!(hidden_ids(&other).await.is_empty(), "no session was made");
    }

    #[tokio::test]
    async fn neither_the_administrator_nor_operators_can_read_a_hidden_session() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let (other, identity, mine) = member_with_agent(&app, "designerprivate").await;
        let made = create_with(&other, &identity, "shared_default", &body(&mine))
            .await
            .unwrap()
            .0;
        let sid = made["id"].as_str().unwrap();
        // The administrator owns and operates the Designer agent; the session is still the member's alone.
        assert!(crate::shared_chat::scope(app.clone(), sid).await.is_err());
        assert!(
            crate::shared_chat::scope(other.clone(), sid).await.is_ok(),
            "its own person reads it"
        );
        // And a Free member runs the Designer's tools on their own agent.
        let run = json!({"id": "r-free", "session_id": sid, "generation": "g", "status": "running",
            "agent_id": "shared_default",
            "pending": {"id": "p1", "action_pending_id": "p1", "name": "designer_read_element", "state": "executing"}});
        other.store.put("run:r-free", &run).await.unwrap();
        let out = execute(
            &other,
            sid,
            "r-free",
            "g",
            "p1",
            "designer_read_element",
            &json!({"element": "composer"}),
        )
        .await
        .unwrap();
        assert_eq!(out["status"], "success", "{out}");
    }

    /// Fix A: a session whose deadline row was lost (a failure after it was saved, or a pass that cleared the row
    /// meanwhile) gets it back on the next visit of its account, and is still erased.
    #[tokio::test]
    async fn a_lost_deadline_row_comes_back() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let me = json!({"_user_id": app.store.current_user_id()});
        let made = create_with(&app, &me, "shared_default", &body("shared_default"))
            .await
            .unwrap()
            .0;
        let sid = made["id"].as_str().unwrap().to_owned();
        let user = app.store.current_user_id().to_owned();
        due::set(&app.store.app_pool, &user, due::HIDDEN_EXPIRY, None)
            .await
            .unwrap();
        expire_account(&app, &user, crate::now()).await.unwrap();
        let rows = due::all(&app.store.app_pool).await.unwrap();
        assert!(
            rows.iter()
                .any(|(u, kind, _)| *u == user && kind == due::HIDDEN_EXPIRY),
            "the deadline is back"
        );
        assert_eq!(expire_due(&app, crate::now() + 86_401).await.unwrap(), 1);
        assert!(app
            .store
            .get(&key("session", &sid))
            .await
            .unwrap()
            .is_none());
    }
}
