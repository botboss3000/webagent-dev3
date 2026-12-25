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
}

/// `POST /designer/sessions`: a new hidden session with the Designer for one element of an agent the caller manages.
/// Unassigned setting, guests and agents the caller does not manage all answer as absent, before any model call.
pub(crate) async fn create(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(body): Json<DesignerSessionBody>,
) -> Api {
    let designer = webagent_configuration::designer::assigned().ok_or_else(absent)?;
    if identity["_role"] == "guest" {
        return Err(absent());
    }
    // As for Broker Steward runs: a Designer that can use any tool beyond its own starts nothing.
    let beyond = tools_beyond(&app, &designer).await?;
    if !beyond.is_empty() {
        tracing::warn!(
            count = beyond.len(),
            "Designer agent has tools beyond its own; no session started"
        );
        return Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "Designer unavailable: it has tools beyond its own".into(),
        ));
    }
    create_with(&app, &identity, &designer, &body).await
}

fn absent() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "Designer unavailable".into())
}

/// `create` once the setting and the Designer's tools are known good.
async fn create_with(
    app: &App,
    identity: &Value,
    designer: &str,
    body: &DesignerSessionBody,
) -> Api {
    if identity["_role"] == "guest" {
        return Err(absent());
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
        return Err(absent());
    }
    // The person's message limits with the Designer, before anything is made (no model call either).
    let access = app
        .store
        .live_access(&user, designer)
        .await
        .ok()
        .filter(|access| access.admitted())
        .ok_or_else(absent)?;
    crate::api::agent_members::enforce_turn_limits(
        app,
        &user,
        designer,
        &access.agent_owner_id,
        &access.capability_level,
        &access.owner_totals(),
    )
    .await?;
    let now = crate::now() as i64;
    // At most one hidden session without a message: the unused one goes, so the number of sessions is bounded by
    // the message limits. Expired ones go too, so the deadline below is the true next one.
    app.store.erase_unused_hidden_sessions().await?;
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
    for (key, value) in prepared.docs.iter_mut() {
        if key.starts_with("session:") {
            value["designer_hidden"] = json!(true);
            value["designer_target"] = json!(body.target_agent);
            value["designer_element"] = json!(element);
            // Private whatever the agent's own setting: its operators, the administrator included, cannot read it.
            value["conversation_privacy"] = json!("private");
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
    let patch = args
        .patch
        .as_object()
        .filter(|patch| !patch.is_empty())
        .ok_or("patch must be a non-empty object")?;
    let mut merged = saved.as_object().cloned().unwrap_or_default();
    webagent_chat::agent_config::merge_patch(&mut merged, patch);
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
/// (paid, so [`may_generate`] keeps it to those who manage the Designer).
const ALSO_ALLOWED: [&str; 3] = ["list_skills", "load_skill", "generate_image"];

/// The tools the Designer agent can use (read as its owner, from its Abilities page) beyond [`TOOLS`] and
/// [`ALSO_ALLOWED`]; a tool without a readable permission counts as usable.
async fn tools_beyond(app: &App, designer: &str) -> std::result::Result<Vec<String>, ApiError> {
    let owner = admin_agent_view(app, designer).await?;
    let caller = owner.store.current_user_id().to_owned();
    let listing = crate::api::ability_admin::read(
        State(owner),
        Extension(json!({"_user_id": caller})),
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
        .filter(|tool| tool["effective"]["permission"] != "off")
        .filter_map(|tool| tool["name"].as_str())
        .filter(|name| !TOOLS.contains(name) && !ALSO_ALLOWED.contains(name))
        .map(str::to_owned)
        .collect();
    beyond.sort();
    beyond.dedup();
    beyond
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
pub(crate) fn refuses_session(assigned: Option<&str>, agent: &str, designer_route: bool) -> bool {
    !designer_route && assigned == Some(agent)
}

/// Whether an agent list shows `agent`: the assigned Designer only to those who manage it (owner, administrators).
pub(crate) fn listed(assigned: Option<&str>, agent: &str, can_manage: bool) -> bool {
    can_manage || assigned != Some(agent)
}

fn admit_with(
    designer: Option<&str>,
    agent: &str,
    session: &Value,
) -> std::result::Result<(), ApiError> {
    if session["designer_hidden"] != true && designer == Some(agent) {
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
            state["state"] = json!({
                "proposal_id": digest(&json!([sid, rid, pending_id])),
                "request_id": rid,
                "element": session["designer_element"],
                "actor_id": user,
                "target_agent": target,
                "session_id": sid,
                "patch": args.patch,
                "summary": summary,
                "chips": args.chips,
                "removes": removes,
                "created_at": now,
                "expires_at": now + PROPOSAL_SECONDS,
            });
            app.store.module_cas(&id, revision, &state).await?;
            Ok(
                json!({"status": "success", "output": {"proposed": true, "removes": removes, "delivery": "the person's open Chat designer, unsaved draft"}}),
            )
        }
    }
}

/// Whether this session may use the paid image generator. The Designer's owner pays for it, and new chats run without
/// asking, so in a hidden session only people who manage the Designer may; every other session keeps its own rules.
pub(crate) async fn may_generate(app: &App, sid: &str) -> anyhow::Result<bool> {
    let Some(session) = app.store.get(&key("session", sid)).await? else {
        return Ok(false);
    };
    if session["designer_hidden"] != true {
        return Ok(true);
    }
    let user = app.store.current_user_id().to_owned();
    let designer = session["agent_id"].as_str().unwrap_or_default();
    Ok(app
        .store
        .agent_authority(&user, designer)
        .await
        .is_ok_and(|r| r["can_manage"] == true))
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
        assert!(check_proposal(&base, &json!({}), &propose(json!({}))).is_err());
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
        // That message makes it used, so the next ones leave it in place.
        // A used one stays; an unused one is replaced by the next.
        let _second = create_with(&app, &me, "shared_default", &body("shared_default"))
            .await
            .unwrap()
            .0;
        let third = create_with(&app, &me, "shared_default", &body("shared_default"))
            .await
            .unwrap()
            .0;
        let mut expected = vec![sid.clone(), third["id"].as_str().unwrap().to_owned()];
        expected.sort();
        let mut ids = hidden_ids(&app).await;
        ids.sort();
        assert_eq!(ids, expected, "the unused second one went");
        let second = third;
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

    /// The paid image generator in a hidden session is for those who manage the Designer, and nobody else.
    #[tokio::test]
    async fn only_who_manages_the_designer_makes_paid_pictures() {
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
        assert!(may_generate(&app, "s-hidden").await.unwrap());
        assert!(!may_generate(&member, "s-hidden").await.unwrap());
        assert!(may_generate(&member, "s-ordinary").await.unwrap());
        assert!(!may_generate(&member, "s-gone").await.unwrap());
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

    /// The real Abilities page handler, read as the Designer's owner: an agent with other tools on is caught.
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

    /// A member with an agent of their own, and their identity.
    async fn member_with_agent(app: &App, name: &str) -> (App, Value, String) {
        // An active Free member (a new account starts pending, and an inactive account cannot create agents).
        let user = crate::plus_tier_moved_tests::member(app, name, "free").await;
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

    /// A member's real hidden session with the Designer (`shared_default`) for an agent of their own, which they manage.
    pub(crate) async fn member_session(app: &App, name: &str) -> (App, String, String) {
        let (scoped, identity, mine) = member_with_agent(app, name).await;
        let made = create_with(&scoped, &identity, "shared_default", &body(&mine))
            .await
            .unwrap()
            .0;
        (scoped, made["id"].as_str().unwrap().to_owned(), mine)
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
