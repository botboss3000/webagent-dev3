//! Permanent coordination identity and cross-session notes. Note content is
//! untrusted evidence; neither approving a topic nor reviewing it grants effects.
use crate::agent_storage::AgentStorageStoreExt;
use crate::store::session::ChatSessionStoreExt;
use crate::store::session::MainNotesStoreExt;
use crate::*;
use axum::Extension;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_access_host_storage::CapabilityStore;
use webagent_chat_host_storage::SharedChatStore;

use crate::store::StoreRootExt;
pub(crate) use webagent_chat::main_chat::{
    action_intent, empty, review_id, scheduled_entry_current, Contribution, Settings,
};
use webagent_chat::main_chat::{public, render_notes, render_updates, request_fields, target};

// The Main Notes state machine is Chat-owned; the host supplies the clock.
fn apply(state: &mut Value, c: &Contribution, origin: &str, approved: bool) -> Result<Value> {
    webagent_chat::main_chat::apply(state, c, origin, approved, now())
}
fn contribute(
    state: &mut Value,
    c: &Contribution,
    origin: &str,
    proposal_id: &str,
    human: bool,
) -> Result<Value> {
    webagent_chat::main_chat::contribute(state, c, origin, proposal_id, human, now())
}
fn error(error: anyhow::Error) -> ApiError {
    ApiError(StatusCode::CONFLICT, error.to_string())
}
fn notes_off() -> ApiError {
    ApiError(
        StatusCode::FORBIDDEN,
        "Main Notes is off for this agent".into(),
    )
}

fn fallback(app: &App, name: &str) -> Option<String> {
    fallback_store(&app.store, name)
}
fn fallback_store(store: &Store, name: &str) -> Option<String> {
    // Only JSON is authoritative. Missing/malformed guidance never gates runtime tools.
    crate::live_assets::main_chat_prompts(&store.root)
        .ok()
        .and_then(|v| {
            v[name]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
        })
}
fn skill_view(app: &App, state: &Value) -> Value {
    let mut skills = json!({});
    for (name, _) in webagent_chat::main_chat::TEXT_FIELDS {
        skills[name] =
            json!({"override":state["skill_overrides"][name],"fallback":fallback(app,name)});
    }
    skills
}
/// The Abilities > Core > Main Notes ability. Off (in any agent's ability settings) keeps
/// the notes stored but drops them and their guidance from every session's context, hides
/// the notes tools and archives the Main Chat.
pub(crate) const ABILITY: &str = "main_notes";
/// Whether agent `agent` has the Main Notes ability on.
pub(crate) async fn ability_on(store: &Store, agent: &str) -> Result<bool> {
    store.main_notes_ability_on(agent).await
}
/// Make agent `agent`'s Main Chat follow its Main Notes ability: on creates a Main Chat
/// (starting from the current notes), off archives it. The caller has already authorized
/// the ability change; names, write mode and skill overrides are kept.
pub(crate) async fn follow_ability(app: &App, agent: &str, on: bool) -> Result<()> {
    let mut scoped = app.clone();
    scoped.store = app.store.for_agent(agent).await?.main_chat_owner().await?;
    let mut state = scoped.store.main_chat_state().await?;
    resolve_chat_session(&mut state, &scoped.store).await?;
    if (state["settings"]["enabled"] == true) == on
        && !state["session_missing"].as_bool().unwrap_or(false)
    {
        return Ok(());
    }
    let mut settings = state["settings"].clone();
    settings["enabled"] = json!(on);
    let overrides = if state["skill_overrides"].is_object() {
        state["skill_overrides"].clone()
    } else {
        json!({})
    };
    let body = json!({"expected_revision":state["revision"],"expected_session_revision":state["session_metadata_revision"],
        "request_id":uuid::Uuid::new_v4().to_string(),"settings":settings,"skill_overrides":overrides,"confirm_deactivation":true});
    let _ = Box::pin(configure_api(Extension(scoped), Json(body)))
        .await
        .map_err(|ApiError(_, message)| anyhow::anyhow!(message))?;
    Ok(())
}
/// Tests: turn agent `agent`'s Main Notes ability on (it is off by default).
#[cfg(test)]
pub(crate) async fn enable_ability_for_test(store: &Store, agent: &str) {
    let scoped = store.for_agent(agent).await.unwrap();
    let levels = scoped.capability_levels(agent).await.unwrap();
    let mut level = levels.levels["operator"].clone();
    level.ability_exposure.insert(
        ABILITY.into(),
        webagent_access::capabilities::Exposure::Loaded,
    );
    scoped
        .save_capability_level(agent, level, levels.revision)
        .await
        .unwrap();
}
/// Tests: turn agent `agent`'s Main Notes ability off.
#[cfg(test)]
pub(crate) async fn disable_ability_for_test(store: &Store, agent: &str) {
    let scoped = store.for_agent(agent).await.unwrap();
    let levels = scoped.capability_levels(agent).await.unwrap();
    let mut level = levels.levels["operator"].clone();
    level
        .ability_exposure
        .insert(ABILITY.into(), webagent_access::capabilities::Exposure::Off);
    scoped
        .save_capability_level(agent, level, levels.revision)
        .await
        .unwrap();
}
#[cfg(test)]
pub(crate) async fn guidance(app: &App, agent: &str, sid: &str) -> Result<Option<String>> {
    guidance_store(&app.store, agent, sid).await
}
pub(crate) async fn guidance_store(
    store: &Store,
    agent: &str,
    sid: &str,
) -> Result<Option<String>> {
    let store = store.for_agent(agent).await?;
    if !ability_on(&store, agent).await? {
        return Ok(None);
    }
    let state = Box::pin(store.main_chat_state()).await?;
    // The stored switch follows the ability (`follow_ability`); both must be on.
    if state["settings"]["enabled"] != true {
        return Ok(None);
    }
    let name = if state["session_id"] == sid {
        "review"
    } else {
        "contribute"
    };
    // The agent's override or the file's text under its heading, with the names filled in.
    let text = webagent_chat::main_chat::guidance(&state, name);
    Ok((!text.trim().is_empty()).then_some(text))
}
/// Whether the step's `access` is the answer [`notes_context_store`] would read itself: the same
/// person and agent. In the built-in Designer a chat's access can be wider than the agent's own, so
/// the notes ask anew there.
fn answers_for_notes(
    access: &crate::access::authority::LiveAccess,
    requester: &str,
    agent: &str,
) -> bool {
    access.principal.user_id == requester
        && access.agent_id == agent
        && !webagent_configuration::designer::is_designer(agent)
}

/// Main Notes context for one model call of session `sid`: the section definitions (how to
/// use the notes, then the whole notes, pinned until `basis` changes at a rewind or block
/// merge) and the updates this session has not received yet, one diff per later notes
/// version another session wrote. The caller adds each update to the session's history,
/// where it stays (and stays cached); a fold keeps it in the trailing group after its new summary block.
pub(crate) async fn notes_context_store(
    store: &Store,
    agent: &str,
    sid: &str,
    requester: &str,
    basis: &str,
    access: Option<&crate::access::authority::LiveAccess>,
) -> Result<(Vec<(String, String)>, Vec<(u64, String)>)> {
    // Same boundary as the tools: shared chat membership never receives the notes.
    if requester != store.current_user_id() {
        return Ok((Vec::new(), Vec::new()));
    }
    let store = store.for_agent(agent).await?;
    let admitted = match access.filter(|access| answers_for_notes(access, requester, agent)) {
        Some(access) => access.admitted(),
        None => store.live_access(requester, agent).await?.admitted(),
    };
    if !admitted || !ability_on(&store, agent).await? {
        return Ok((Vec::new(), Vec::new()));
    }
    let state = Box::pin(store.main_chat_state()).await?;
    let version = state["notes_version"].as_u64().unwrap_or(0);
    let key = format!("session_main_notes:{sid}");
    let saved = store.get(&key).await?;
    let mut view = match saved.clone() {
        Some(view)
            if view["agent_id"] == agent
                && view["history_basis"] == basis
                && view["version"].as_u64().is_some_and(|seen| seen <= version) =>
        {
            view
        }
        _ => {
            json!({"agent_id":agent,"history_basis":basis,"version":version,"snapshot":render_notes(&state)})
        }
    };
    let seen = view["version"].as_u64().unwrap_or(0);
    let updates = if version > seen {
        view["version"] = json!(version);
        render_updates(&state, seen, sid)
    } else {
        Vec::new()
    };
    if saved.as_ref() != Some(&view) {
        store.put(&key, &view).await?;
    }
    let mut definitions = Vec::new();
    // How to use the notes leads the notes section (default from the prompt files, the
    // agent's own override when set).
    if let Some(guidance) = Box::pin(guidance_store(&store, agent, sid)).await? {
        definitions.push(("main-notes-guidance".to_owned(), guidance));
    }
    if let Some(snapshot) = view["snapshot"].as_str() {
        definitions.push(("main-notes".to_owned(), snapshot.to_owned()));
    }
    Ok((definitions, updates))
}
async fn agent_scope(
    app: &App,
    identity: &Value,
    id: &str,
    manage: bool,
) -> std::result::Result<(App, Value), ApiError> {
    let actor = identity["_user_id"]
        .as_str()
        .ok_or_else(|| ApiError(StatusCode::FORBIDDEN, "Agent access unavailable".into()))?;
    let rights = app
        .store
        .agent_authority(actor, id)
        .await
        .map_err(|_| ApiError(StatusCode::NOT_FOUND, "Agent not found".into()))?;
    if manage && rights["can_manage"] != true
        || !manage
            && rights["can_manage"] != true
            && !app
                .store
                .live_access(actor, id)
                .await
                .is_ok_and(|a| a.admitted())
    {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Agent access unavailable".into(),
        ));
    }
    // A manager works on the owner's notes, which also hold the agent's Main Chat settings;
    // every other user has their own notes and Main Chat with the agent.
    let mut scoped = app.clone();
    let agent = app.store.for_agent(id).await?;
    scoped.store = if rights["can_manage"] == true {
        agent.main_chat_owner().await?
    } else {
        agent.for_user(actor).await?
    };
    Ok((scoped, rights))
}
/// Open the caller's own Main Chat with agent `id`, creating it the first time: one per user
/// per agent, for app users and widget visitors alike, while the agent's Main Notes ability
/// and settings are on. Returns `{session_id}` (null while Main Notes is off).
pub(crate) async fn agent_open(Extension(app): Extension<App>, Path(id): Path<String>) -> Api {
    let user = app.store.current_user_id().to_owned();
    let agent = app.store.for_agent(&id).await?;
    if !agent.live_access(&user, &id).await?.admitted() {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Agent access unavailable".into(),
        ));
    }
    if !ability_on(&app.store, &id).await? {
        return Ok(Json(json!({"session_id":null})));
    }
    let mut scoped = app.clone();
    scoped.store = agent;
    let _guard = app.gate.lock().await;
    let mut state = scoped.store.main_chat_state().await?;
    resolve_chat_session(&mut state, &scoped.store).await?;
    if state["settings"]["enabled"] != true {
        return Ok(Json(json!({"session_id":null})));
    }
    if let Some(sid) = state["session_id"].as_str() {
        return Ok(Json(json!({"session_id":sid})));
    }
    let mut prepared = crate::api::chat_sessions::prepare_session_id(
        &scoped,
        &json!({"title":state["settings"]["chat_name"],"agent_id":id}),
        None,
    )
    .await?;
    let sid = prepared.result["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| bad("Main Chat unavailable"))?;
    prepared.docs[0].1["main_chat"] = json!(true);
    prepared.docs[0].1["main_chat_agent_id"] = json!(id);
    let mut extra = prepared.docs;
    extra.push((
        key("session_ability_state", &sid),
        json!({"revision":0,"active":["automation"],"suppressed":[]}),
    ));
    let expected = state["revision"].as_u64().unwrap_or(0);
    let request = uuid::Uuid::new_v4().to_string();
    let result = scoped
        .store
        .main_chat_change(
            expected,
            &request,
            &digest(&json!(["open", sid])),
            extra,
            |state| {
                state["session_id"] = json!(sid);
                Ok(json!({"session_id":sid}))
            },
        )
        .await
        .map_err(error)?;
    scoped
        .store
        .register_shared_session(&user, &sid, &id)
        .await?;
    scoped.store.index_main_chat_user(&id).await?;
    wake::notify(&scoped).await;
    Ok(Json(json!({"session_id":result["session_id"]})))
}
/// Refuses Main Notes to someone whose level on `agent` does not have them.
async fn notes_control(app: &App, agent: &str) -> std::result::Result<(), ApiError> {
    use webagent_chat::controls::{Action, Viewer};
    let access = app
        .store
        .live_access(app.store.current_user_id(), agent)
        .await?;
    let chat = crate::chat_config::chat(&app.store, agent).await?;
    if chat.held(&Viewer::of(&access)).allows(Action::MainNotes) {
        Ok(())
    } else {
        Err(crate::chat_config::refused(Action::MainNotes))
    }
}
pub(crate) async fn agent_read(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    let (scoped, rights) = agent_scope(&app, &identity, &id, false).await?;
    let ability = ability_on(&app.store, &id).await?;
    if rights["can_manage"] == true {
        // An agent whose Main Notes ability was on before Main Chat followed it gets its
        // Main Chat when a manager first opens these settings.
        follow_ability(&app, &id, ability).await?;
    } else if ability {
        notes_control(&app, &id).await?;
    }
    if !ability {
        // Off is a hard off for people too: no saved notes, proposals, settings or skill text.
        return Ok(Json(json!({
            "agent_id": id,
            "can_manage": rights["can_manage"].clone(),
            "ability_enabled": false,
        })));
    }
    let mut state = read_api(Extension(scoped)).await?.0;
    // The agent's own instructions are its managers' business.
    if let (true, Some(fields)) = (rights["can_manage"] != true, state.as_object_mut()) {
        fields.remove("skills");
        fields.remove("skill_overrides");
    }
    state["can_manage"] = rights["can_manage"].clone();
    state["ability_enabled"] = json!(true);
    Ok(Json(state))
}
pub(crate) async fn agent_configure(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Api {
    let (app, _) = agent_scope(&app, &identity, &id, true).await?;
    configure_api(Extension(app), Json(body)).await
}
pub(crate) async fn agent_write(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Api {
    let (app, rights) = agent_scope(&app, &identity, &id, false).await?;
    if !ability_on(&app.store, &id).await? {
        return Err(notes_off());
    }
    if rights["can_manage"] != true {
        notes_control(&app, &id).await?;
        // The agent reads the notes in every chat of this person. An invalid contribution is
        // refused by `write_api`.
        if let Ok(c) = serde_json::from_value::<Contribution>(body["contribution"].clone()) {
            let actor = app.store.current_user_id();
            crate::manager::admit_agent_text(&app, &id, actor, &c.words()).await?;
        }
    }
    write_api(Extension(app), Json(body)).await
}
pub(crate) async fn agent_decide(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Path((agent, id)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Api {
    let (app, rights) = agent_scope(&app, &identity, &agent, false).await?;
    if !ability_on(&app.store, &agent).await? {
        return Err(notes_off());
    }
    if rights["can_manage"] != true {
        notes_control(&app, &agent).await?;
        if body["approve"] == true {
            let state = app.store.main_chat_state().await?;
            let proposed = state["proposals"][&id]["contribution"].clone();
            if let Ok(c) = serde_json::from_value::<Contribution>(proposed) {
                let actor = app.store.current_user_id();
                crate::manager::admit_agent_text(&app, &agent, actor, &c.words()).await?;
            }
        }
    }
    decide_api(Extension(app), Path(id), Json(body)).await
}
/// Deletes one Main Notes topic; managers only, revision- and request-checked like writes.
pub(crate) async fn agent_delete_topic(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Path((agent, id)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Api {
    let (app, _) = agent_scope(&app, &identity, &agent, true).await?;
    if !ability_on(&app.store, &agent).await? {
        return Err(notes_off());
    }
    let (expected, request) = request_fields(&body).map_err(error)?;
    let result = app
        .store
        .main_chat_change(
            expected,
            &request,
            &digest(&json!(["delete_topic", id])),
            vec![],
            |state| webagent_chat::main_chat::delete_topic(state, &id),
        )
        .await
        .map_err(error)?;
    wake::notify(&app).await;
    Ok(Json(result))
}
/// Point the notes state at its Main Chat session. A session that no longer exists is
/// dropped: keeping it would hand every page a dead link and a 404 event stream.
async fn resolve_chat_session(state: &mut Value, store: &Store) -> Result<()> {
    let Some(sid) = state["session_id"].as_str().map(str::to_owned) else {
        return Ok(());
    };
    match store.get(&key("session", &sid)).await? {
        Some(session) => {
            state["settings"]["chat_name"] = session["title"].clone();
            state["session_metadata_revision"] = session["metadata_revision"].clone();
        }
        None => {
            // Kept for tracing a recurrence: the stored link names a session record that is gone.
            tracing::warn!(session_id = %sid, "Main Chat session record missing; the next save recreates it");
            state["session_id"] = Value::Null;
            state["session_missing"] = json!(true);
        }
    }
    Ok(())
}

pub(crate) async fn read_api(Extension(app): Extension<App>) -> Api {
    let mut state = app.store.main_chat_state().await?;
    resolve_chat_session(&mut state, &app.store).await?;
    // Rough size of the whole notes as each session's context carries them (about 4 bytes per token).
    state["notes_context_tokens"] =
        json!(render_notes(&state).map_or(0, |text| text.len().div_ceil(4)));
    let automation = app.store.module_state("automation").await?;
    state["review_status"] = json!(if state["settings"]["enabled"] != true {
        "disabled"
    } else if !crate::modules::available("automation") {
        "automation_unavailable"
    } else {
        automation["state"]["definitions"][review_id(app.store.current_agent_id())]["status"]
            .as_str()
            .unwrap_or("awaiting_subscription")
    });
    state["agent_id"] = json!(app.store.current_agent_id());
    state["skills"] = skill_view(&app, &state);
    Ok(Json(public(&state)))
}
pub(crate) async fn configure_api(Extension(app): Extension<App>, Json(body): Json<Value>) -> Api {
    let (expected, request) = request_fields(&body).map_err(error)?;
    let settings: Settings = serde_json::from_value(body["settings"].clone())
        .map_err(|_| bad("Invalid Main Chat settings"))?;
    settings.validate().map_err(error)?;
    let overrides = body["skill_overrides"]
        .as_object()
        .ok_or_else(|| bad("Skill overrides required"))?;
    let keys = webagent_chat::main_chat::TEXT_FIELDS.map(|(name, _)| name);
    if overrides.keys().any(|k| !keys.contains(&k.as_str())) {
        return Err(bad("Unknown Main Chat skill"));
    }
    let mut skills = json!({});
    for name in keys {
        skills[name] = match overrides.get(name) {
            // A field the caller leaves out has no override (an older form sends only two).
            None | Some(Value::Null) => Value::Null,
            Some(Value::String(text)) if text.len() <= 65536 => {
                if text.trim().is_empty() {
                    Value::Null
                } else {
                    json!(text)
                }
            }
            _ => return Err(bad("Invalid Main Chat skill override")),
        };
    }
    let agent_id = app.store.current_agent_id().to_owned();
    if settings.enabled && !ability_on(&app.store, &agent_id).await? {
        return Err(notes_off());
    }
    let _guard = app.gate.lock().await;
    let previous = app.store.main_chat_state().await?;
    if previous["settings"]["enabled"] == true
        && !settings.enabled
        && body["confirm_deactivation"] != true
    {
        return Err(bad(
            "Confirm deactivation: this Main Chat session is archived and never reused; enabling again creates a new Main Chat",
        ));
    }
    let mut extra = vec![];
    let mut sid = previous["session_id"].as_str().map(str::to_owned);
    // A link to a session record that is gone is replaced; there is nothing left to rename.
    let mut stale = false;
    if let Some(gone) = sid.clone() {
        if app.store.get(&key("session", &gone)).await?.is_none() {
            tracing::warn!(session_id = %gone, "Main Chat session record missing; creating a new one");
            sid = None;
            stale = true;
        }
    }
    if settings.enabled && sid.is_none() {
        let mut prepared = crate::api::chat_sessions::prepare_session_id(
            &app,
            &json!({"title":settings.chat_name,"agent_id":app.store.current_agent_id()}),
            None,
        )
        .await?;
        sid = prepared.result["id"].as_str().map(str::to_owned);
        prepared.docs[0].1["main_chat"] = json!(true);
        prepared.docs[0].1["main_chat_agent_id"] = json!(app.store.current_agent_id());
        extra = prepared.docs;
        extra.push((
            key("session_ability_state", sid.as_deref().unwrap_or("")),
            json!({"revision":0,"active":["automation"],"suppressed":[]}),
        ));
    }
    let result=app.store.main_chat_change(expected,&request,&digest(&body),extra,|state| {
        state["settings"]=serde_json::to_value(&settings)?;
        state["skill_overrides"]=skills.clone();
        if !stale {
            state["_rename_expected_revision"]=body["expected_session_revision"].clone();
        }
        state["session_id"]=if settings.enabled {json!(sid)}else{Value::Null};
        Ok(json!({"configured":true,"agent_id":app.store.current_agent_id(),"session_id":state["session_id"],"revision":expected+1}))
    }).await.map_err(error)?;
    if let Some(sid) = result["session_id"].as_str() {
        app.store
            .register_shared_session(
                app.store.current_user_id(),
                sid,
                app.store.current_agent_id(),
            )
            .await?;
    }
    wake::notify(&app).await;
    Ok(Json(result))
}
pub(crate) async fn write_api(Extension(app): Extension<App>, Json(body): Json<Value>) -> Api {
    let (expected, request) = request_fields(&body).map_err(error)?;
    let c: Contribution = serde_json::from_value(body["contribution"].clone())
        .map_err(|_| bad("Invalid contribution"))?;
    let sid = "human".to_owned();
    let result = app
        .store
        .main_chat_change(expected, &request, &digest(&body), vec![], |state| {
            contribute(state, &c, &sid, &request, true)
        })
        .await
        .map_err(error)?;
    wake::notify(&app).await;
    Ok(Json(result))
}
pub(crate) async fn decide_api(
    Extension(app): Extension<App>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Api {
    let (expected, request) = request_fields(&body).map_err(error)?;
    let accept = body["approve"]
        .as_bool()
        .ok_or_else(|| bad("Approval decision required"))?;
    let result = app
        .store
        .main_chat_change(
            expected,
            &request,
            &digest(&json!([id, body])),
            vec![],
            |state| {
                let proposal = state["proposals"][&id].clone();
                if proposal["status"] != "pending" {
                    return Err(anyhow!("Proposal is not pending"));
                }
                let c: Contribution = serde_json::from_value(proposal["contribution"].clone())?;
                if accept {
                    if state["topics"][target(state, &c)]["revision"]
                        .as_u64()
                        .unwrap_or(0)
                        != proposal["topic_revision"].as_u64().unwrap_or(0)
                    {
                        return Err(anyhow!("Topic changed; review a fresh proposal"));
                    }
                    let result = apply(
                        state,
                        &c,
                        proposal["origin_session_id"].as_str().unwrap_or(""),
                        true,
                    )?;
                    state["proposals"][&id]["status"] = json!("approved");
                    Ok(result)
                } else {
                    state["proposals"][&id]["status"] = json!("rejected");
                    Ok(json!({"status":"rejected"}))
                }
            },
        )
        .await
        .map_err(error)?;
    wake::notify(&app).await;
    Ok(Json(result))
}
/// The notes store for the Main Notes tools in session `sid`: only the session's owner,
/// with live access to its agent, reads or writes the notes; shared chat membership grants
/// no notes authority.
async fn tool_store(app: &App, sid: &str) -> Result<Store> {
    let actor = crate::shared_chat::actor(app);
    if actor != app.store.current_user_id() {
        return Err(anyhow!(
            "Shared chat membership does not authorize private Main Notes tools"
        ));
    }
    let agent = session_agent_id(app, sid).await?;
    let store = app.store.for_user(actor).await?.for_agent(&agent).await?;
    if !store.live_access(actor, &agent).await?.admitted() {
        return Err(anyhow!("Main Notes access revoked"));
    }
    if !ability_on(&store, &agent).await? {
        return Err(anyhow!("Main Notes is off for this agent"));
    }
    Ok(store)
}
/// The notes state `main_notes_read` pages through, for session `sid`.
pub(crate) async fn tool_state(app: &App, sid: &str) -> Result<Value> {
    tool_store(app, sid).await?.main_chat_state().await
}
/// Apply `main_notes_write`'s contribution `c` for session `sid` at revision `expected`
/// under `request` (a retry with the same `fingerprint` replays), then wake the Main Chat.
pub(crate) async fn tool_contribute(
    app: &App,
    sid: &str,
    expected: u64,
    request: &str,
    fingerprint: &str,
    c: Contribution,
) -> Result<Value> {
    let result = tool_store(app, sid)
        .await?
        .main_chat_change(expected, request, fingerprint, vec![], |state| {
            contribute(state, &c, sid, request, false)
        })
        .await?;
    wake::notify(app).await;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::session::ChatSessionStoreExt;
    use crate::store::session::MainNotesStoreExt;
    fn contribution() -> Contribution {
        serde_json::from_value(json!({"topic_id":"goal","title":"Goal","scope":"Track deployment blockers","entry":{"id":"next","text":"Review the blocker","state":"open","sources":["session:source"]}})).unwrap()
    }
    #[tokio::test]
    async fn a_missing_chat_session_is_dropped_and_a_live_one_kept() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let mut stale = json!({"session_id":"4a4cfc57-19bf-420c-8eec-be9ca546d59c",
            "settings":{"chat_name":"x"}});
        resolve_chat_session(&mut stale, &app.store).await.unwrap();
        assert!(stale["session_id"].is_null(), "{stale}");
        assert_eq!(stale["session_missing"], json!(true));
        let live = crate::runtime_tests::conversation(&app).await;
        let mut state = json!({"session_id":live,"settings":{}});
        resolve_chat_session(&mut state, &app.store).await.unwrap();
        assert_eq!(state["session_id"], json!(live));
        assert!(state["settings"]["chat_name"].is_string());
    }

    #[tokio::test]
    async fn notes_context_pins_a_snapshot_and_adds_other_sessions_updates() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        enable_ability_for_test(&app.store, "shared_default").await;
        let store = app.store.clone();
        let user = store.current_user_id().to_owned();
        let defs = |sid: &'static str, basis: &'static str| {
            let store = store.clone();
            let user = user.clone();
            async move {
                notes_context_store(&store, "shared_default", sid, &user, basis, None)
                    .await
                    .unwrap()
            }
        };
        let (sections, updates) = defs("s1", "b1").await;
        assert!(sections.is_empty() && updates.is_empty());
        let c = contribution();
        store
            .main_chat_change(0, "from-s2", "a", vec![], |s| {
                contribute(s, &c, "s2", "from-s2", false)
            })
            .await
            .unwrap();
        // Another session's change arrives once, as a diff for the caller's history.
        let (sections, updates) = defs("s1", "b1").await;
        assert!(sections.is_empty());
        assert_eq!(updates.len(), 1);
        assert!(updates[0].1.contains("Added: Review the blocker"));
        assert!(defs("s1", "b1").await.1.is_empty());
        // The session's own write adds nothing.
        let mut own = c.clone();
        own.entry.state = "done".into();
        store
            .main_chat_change(1, "from-s1", "b", vec![], |s| {
                contribute(s, &own, "s1", "from-s1", false)
            })
            .await
            .unwrap();
        assert!(defs("s1", "b1").await.1.is_empty());
        // A new history basis (compaction) folds everything into one snapshot.
        let (rebuilt, updates) = defs("s1", "b2").await;
        assert!(updates.is_empty());
        assert_eq!(rebuilt.len(), 1);
        assert_eq!(rebuilt[0].0, "main-notes");
        assert!(rebuilt[0].1.contains("(done) Review the blocker"));
        let (sections, updates) =
            notes_context_store(&store, "shared_default", "s1", "someone-else", "b2", None)
                .await
                .unwrap();
        assert!(sections.is_empty() && updates.is_empty());
    }
    /// The step's access decides about the notes only for the person and the agent it was read for;
    /// any other answer is not used, and the access is read anew (#902).
    #[tokio::test]
    async fn notes_take_the_steps_access_only_for_the_same_person_and_agent() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        enable_ability_for_test(&app.store, "shared_default").await;
        let store = app.store.clone();
        let user = store.current_user_id().to_owned();
        let c = contribution();
        store
            .main_chat_change(0, "write", "a", vec![], |s| {
                contribute(s, &c, "s2", "write", false)
            })
            .await
            .unwrap();
        let allowed = store.live_access(&user, "shared_default").await.unwrap();
        assert!(allowed.admitted());
        let mut ended = allowed.clone();
        ended.relationship = crate::access::Relationship::Revoked;
        assert!(!ended.admitted());
        let mut other_person = ended.clone();
        other_person.principal.user_id = "someone-else".into();
        let mut other_agent = ended.clone();
        other_agent.agent_id = "another-agent".into();
        for (sid, access, shown) in [
            ("s3", &allowed, true),
            ("s4", &ended, false),
            ("s5", &other_person, true),
            ("s6", &other_agent, true),
        ] {
            let (sections, _) =
                notes_context_store(&store, "shared_default", sid, &user, "b1", Some(access))
                    .await
                    .unwrap();
            assert_eq!(!sections.is_empty(), shown, "{sid}");
        }
        // In the built-in Designer a chat may admit more than the agent does.
        let designer = webagent_configuration::designer::AGENT;
        let mut in_designer = allowed.clone();
        in_designer.agent_id = designer.into();
        assert!(answers_for_notes(&allowed, &user, "shared_default"));
        assert!(!answers_for_notes(&in_designer, &user, designer));
    }
    /// #641: deleting a chat for good takes its own copy of the Main Notes and its sub-agents'
    /// copies; the notes, another chat's copy and an archived chat's copy stay. The same for
    /// the chat's tool-result list, kept in a record of its own (#503).
    #[tokio::test]
    async fn a_permanent_deletion_takes_only_the_chats_own_notes_copies() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        enable_ability_for_test(&app.store, "shared_default").await;
        let store = app.store.clone();
        let user = store.current_user_id().to_owned();
        let parent = crate::runtime_tests::conversation(&app).await;
        let other = crate::runtime_tests::conversation(&app).await;
        let child = crate::uuid();
        store
            .put(
                &format!("session:{child}"),
                &json!({"id":child,"agent_id":"shared_default","title":"t",
                    "parent_session_id":parent}),
            )
            .await
            .unwrap();
        let c = contribution();
        store
            .main_chat_change(0, "write", "a", vec![], |s| {
                contribute(s, &c, "s2", "write", false)
            })
            .await
            .unwrap();
        let mut copies = Vec::new();
        for sid in [parent.as_str(), child.as_str(), other.as_str()] {
            notes_context_store(&store, "shared_default", sid, &user, "b1", None)
                .await
                .unwrap();
            let copy = store
                .get(&format!("session_main_notes:{sid}"))
                .await
                .unwrap()
                .expect("the chat has its copy");
            assert!(copy["snapshot"]
                .as_str()
                .unwrap()
                .contains("Review the blocker"));
            copies.push(copy);
            store
                .put(&format!("session_projection:{sid}"), &json!({"of":sid}))
                .await
                .unwrap();
        }
        let notes = store.main_chat_state().await.unwrap();
        let revision = |sid: String| {
            let store = store.clone();
            async move {
                store.get(&format!("session:{sid}")).await.unwrap().unwrap()["metadata_revision"]
                    .as_u64()
                    .unwrap_or(0)
            }
        };
        let body = |request: &str, revision| crate::store::session::SessionLifecycle {
            client_request_id: request.into(),
            expected_revision: revision,
        };
        // Archived, opened again and archived once more: the copy stays as it was.
        for (request, unarchive) in [("archive", false), ("open", true), ("archive-2", false)] {
            let at = revision(parent.clone()).await;
            let changed = store
                .lifecycle_session(&parent, &body(request, at), unarchive)
                .await
                .unwrap();
            assert!(matches!(
                changed,
                crate::store::session::SessionPatchOutcome::Saved(_)
            ));
            let copy = store
                .get(&format!("session_main_notes:{parent}"))
                .await
                .unwrap();
            assert_eq!(copy.as_ref(), Some(&copies[0]), "{request}");
            let list = store
                .get(&format!("session_projection:{parent}"))
                .await
                .unwrap();
            assert!(list.is_some(), "{request}");
        }
        for document in webagent_access::browser_choice::chat_documents(&parent) {
            app.store
                .put(&document, &json!({"of":parent}))
                .await
                .unwrap();
        }
        let at = revision(parent.clone()).await;
        assert!(crate::delete_session_api(
            webagent_app_state::State(app.clone()),
            axum::extract::Path(parent.clone()),
            axum::Json(body("delete", at)),
        )
        .await
        .is_ok());
        for document in webagent_access::browser_choice::chat_documents(&parent) {
            let left = app.store.get(&document).await.unwrap();
            assert!(left.is_none(), "{document}");
        }
        for sid in [parent.as_str(), child.as_str()] {
            let marker = store.get(&format!("session:{sid}")).await.unwrap().unwrap();
            assert_eq!(marker["status"], "deleted", "{sid}");
            for own in ["session_main_notes", "session_projection"] {
                let left = store.get(&format!("{own}:{sid}")).await.unwrap();
                assert!(left.is_none(), "{own}:{sid}");
            }
        }
        let list = store
            .get(&format!("session_projection:{other}"))
            .await
            .unwrap();
        assert_eq!(list, Some(json!({"of":other})));
        let kept = store
            .get(&format!("session_main_notes:{other}"))
            .await
            .unwrap();
        assert_eq!(kept.as_ref(), Some(&copies[2]));
        let after = store.main_chat_state().await.unwrap();
        assert_eq!(after["topics"], notes["topics"]);
        assert_eq!(after["notes_version"], notes["notes_version"]);
    }

    #[tokio::test]
    async fn storage_receipts_isolation_events_and_restart() {
        let (root, app) = crate::runtime_tests::fixture().await;
        let store = app.store.clone();
        let docs = vec![(
            "session:main".into(),
            json!({"id":"main","agent_id":"shared_default","main_chat":true,"main_chat_agent_id":"shared_default"}),
        )];
        store
            .main_chat_change(0, "init", "init", docs, |s| {
                s["settings"]["enabled"] = json!(true);
                s["session_id"] = json!("main");
                Ok(json!({"initialized":true}))
            })
            .await
            .unwrap();
        let c = contribution();
        let output = store
            .main_chat_change(1, "note", "same", vec![], |s| {
                contribute(s, &c, "human", "p", true)
            })
            .await
            .unwrap();
        let duplicate = store
            .main_chat_change(0, "note", "same", vec![], |_| {
                panic!("duplicate must not apply")
            })
            .await
            .unwrap();
        assert_eq!(output, duplicate);
        assert!(store
            .main_chat_change(2, "note", "changed", vec![], |_| Ok(Value::Null))
            .await
            .is_err());
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM notification_stage WHERE type='main_notes.updated'",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(count, 1);
        let mut progress = c.clone();
        progress.entry.state = "blocked".into();
        progress.entry.progress = Some("Verified".into());
        let quiet = store
            .main_chat_change(2, "quiet", "quiet", vec![], |s| {
                contribute(s, &progress, "main", "quiet", true)
            })
            .await
            .unwrap();
        assert_eq!(quiet["change"]["review_required"], false);
        let notifications: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM notification_stage WHERE type='main_notes.updated'",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(notifications, 2);
        let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='main_chat'")
            .fetch_one(&store.agent_pool)
            .await
            .unwrap();
        assert!(serde_json::from_slice::<Value>(&raw).is_err());
        let other = store.create_guest_account().await.unwrap();
        let other = store
            .for_user(other["user_id"].as_str().unwrap())
            .await
            .unwrap();
        // Another account has its own notes with this agent, not the owner's.
        assert_eq!(other.main_chat_state().await.unwrap()["notes_version"], 0);
        let restored = Store::open(root.path()).await.unwrap();
        assert_eq!(
            restored.main_chat_state().await.unwrap()["notes_version"],
            2
        );
        restored
            .put(
                "session:main",
                &json!({"id":"main","checkpoint_input":[],"checkpoint_through":100}),
            )
            .await
            .unwrap();
        assert_eq!(
            restored.get("session:main").await.unwrap().unwrap()["main_chat"],
            true
        );
        assert_eq!(
            restored.main_chat_state().await.unwrap()["notes_version"],
            2
        );
        let req = crate::store::session::SessionLifecycle {
            client_request_id: "delete".into(),
            expected_revision: 0,
        };
        assert!(matches!(
            restored
                .lifecycle_session("main", &req, false)
                .await
                .unwrap(),
            crate::store::session::SessionPatchOutcome::Conflict(_)
        ));
        assert!(matches!(
            restored.delete_session("main", &req).await.unwrap(),
            crate::store::session::SessionPatchOutcome::Conflict(_)
        ));
        let a = store.clone();
        let b = restored.clone();
        let (a, b) = tokio::join!(
            a.main_chat_change(3, "a", "a", vec![], |s| {
                s["settings"]["notes_name"] = json!("A");
                Ok(Value::Null)
            }),
            b.main_chat_change(3, "b", "b", vec![], |s| {
                s["settings"]["notes_name"] = json!("B");
                Ok(Value::Null)
            })
        );
        assert_ne!(a.is_ok(), b.is_ok());
    }
}

#[cfg(test)]
mod api_tests {
    use super::*;
    use crate::agent_storage::AgentStorageStoreExt;
    use crate::store::session::ChatSessionStoreExt;
    async fn second(app: &App) -> App {
        let pool = crate::agent_storage::open_agent_pool(&app.store.root, "agent-two")
            .await
            .unwrap();
        sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES('agent-two','Second','','openai_subscription','fixture','active',?,1,0,0)")
            .bind(app.store.seal(&json!({"owner_id":"admin","ability_revision":0})).unwrap()).execute(&pool).await.unwrap();
        pool.close().await;
        app.store
            .register_agent("agent-two", "admin")
            .await
            .unwrap();
        app.store
            .set_agent_membership("admin", "agent-two", crate::access::Relationship::Owner, 0)
            .await
            .unwrap();
        let mut scoped = app.clone();
        scoped.store = app.store.for_agent("agent-two").await.unwrap();
        scoped
    }
    fn config(revision: u64, session_revision: Value, request: &str, enabled: bool) -> Value {
        json!({"expected_revision":revision,"expected_session_revision":session_revision,"request_id":request,
            "settings":{"enabled":enabled,"chat_name":"Coordinator","notes_name":"Agent Notes","write_mode":"new_topics"},
            "skill_overrides":{"contribute":"Contribute sentinel","review":"Review sentinel"}})
    }
    #[tokio::test]
    async fn each_user_has_their_own_main_chat_and_notes_under_the_agents_settings() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        enable_ability_for_test(&app.store, "shared_default").await;
        // The owner turns Main Chat on; their state holds the agent's settings.
        let owner = configure_api(
            Extension(app.clone()),
            Json(config(0, Value::Null, "enable", true)),
        )
        .await
        .unwrap()
        .0;
        let account = app
            .store
            .create_user_account("notes-member", "fixture-long-password-hash")
            .await
            .unwrap();
        let member = account["user_id"].as_str().unwrap().to_owned();
        app.store
            .update_account_access(&member, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        app.store
            .set_agent_membership(
                &member,
                "shared_default",
                crate::access::Relationship::Member,
                0,
            )
            .await
            .unwrap();
        let mut caller = app.clone();
        caller.store = app.store.for_user(&member).await.unwrap();
        let open = || agent_open(Extension(caller.clone()), Path("shared_default".into()));
        let opened = open().await.unwrap().0;
        let sid = opened["session_id"].as_str().unwrap().to_owned();
        assert_ne!(json!(sid), owner["session_id"]);
        // Opening again returns the same chat; it is the member's own, flagged Main Chat.
        assert_eq!(open().await.unwrap().0["session_id"], json!(sid));
        let session = caller.store.get(&key("session", &sid)).await.unwrap();
        assert_eq!(session.unwrap()["main_chat"], true);
        assert!(app
            .store
            .get(&key("session", &sid))
            .await
            .unwrap()
            .is_none());
        assert!(caller
            .store
            .main_chat_agent_ids()
            .await
            .unwrap()
            .contains(&"shared_default".to_owned()));
        // The member's notes follow the agent's settings but are their own.
        let mut scoped = caller.clone();
        scoped.store = caller.store.for_agent("shared_default").await.unwrap();
        let state = scoped.store.main_chat_state().await.unwrap();
        assert_eq!(state["settings"]["chat_name"], "Coordinator");
        assert_eq!(state["session_id"], json!(sid));
        let c = json!({"topic_id":"mine","title":"Mine","scope":"A member goal","entry":{"id":"step","text":"Ask about it","state":"open"}});
        let _ = write_api(
            Extension(scoped.clone()),
            Json(json!({"expected_revision":state["revision"],"request_id":"member-note","contribution":c})),
        )
        .await
        .unwrap();
        let mine = scoped.store.main_chat_state().await.unwrap();
        assert!(mine["topics"]["mine"].is_object(), "{mine}");
        let owners = app.store.main_chat_state().await.unwrap();
        assert!(owners["topics"].get("mine").is_none());
        assert_eq!(owners["session_id"], owner["session_id"]);
        // A member reading the agent's notes route sees their own notes.
        let read = agent_read(
            Extension(app.clone()),
            Extension(json!({"_user_id":member})),
            Path("shared_default".into()),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(read["session_id"], json!(sid));
        // Main Notes off for the agent: nothing is opened.
        let current = read_api(Extension(app.clone())).await.unwrap().0;
        let mut off = current.clone();
        off["settings"]["enabled"] = json!(false);
        let _ = configure_api(
            Extension(app.clone()),
            Json(json!({"expected_revision":current["revision"],"expected_session_revision":current["session_metadata_revision"],
                "request_id":"disable","settings":off["settings"],"skill_overrides":{},"confirm_deactivation":true})),
        )
        .await
        .unwrap();
        assert!(open().await.unwrap().0["session_id"].is_null());
    }
    /// Every automation pass opens all agents of this list, so one that is gone would end it.
    #[tokio::test]
    async fn a_deleted_agent_leaves_the_main_chat_list_of_who_opened_it() {
        use crate::plus_tier_moved_tests::{add_tier, member, owned_agent};
        let (_root, app) = crate::runtime_tests::fixture().await;
        add_tier(&app, "plus").await;
        let alice = member(&app, "gone-alice", "plus").await;
        let bob = member(&app, "gone-bob", "plus").await;
        let gone = owned_agent(&app, &alice).await;
        let own = owned_agent(&app, &bob).await;
        let view = app.store.for_user(&bob).await.unwrap();
        for agent in ["shared_default", &gone] {
            view.index_main_chat_user(agent).await.unwrap();
        }
        let listed = view.main_chat_agent_ids().await.unwrap();
        assert!(listed.contains(&gone), "{listed:?}");
        app.store.unregister_agent(&gone).await.unwrap();
        let listed = view.main_chat_agent_ids().await.unwrap();
        for agent in &listed {
            ability_on(&view, agent).await.unwrap();
        }
        let mut kept = vec![own, "shared_default".to_owned()];
        kept.sort();
        assert_eq!(listed, kept);
    }
    #[tokio::test]
    async fn a_save_recreates_a_missing_main_chat_session() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        enable_ability_for_test(&app.store, "shared_default").await;
        let first = configure_api(
            Extension(app.clone()),
            Json(config(0, Value::Null, "enable", true)),
        )
        .await
        .unwrap()
        .0;
        let gone = first["session_id"].as_str().unwrap().to_owned();
        app.store.delete(&key("session", &gone)).await.unwrap();
        let read = read_api(Extension(app.clone())).await.unwrap().0;
        assert_eq!(read["session_missing"], json!(true), "{read}");
        let saved = configure_api(
            Extension(app.clone()),
            Json(config(1, Value::Null, "repair", true)),
        )
        .await
        .unwrap()
        .0;
        let fresh = saved["session_id"].as_str().unwrap();
        assert_ne!(fresh, gone);
        assert!(app
            .store
            .get(&key("session", fresh))
            .await
            .unwrap()
            .is_some());
        let read = read_api(Extension(app.clone())).await.unwrap().0;
        assert_eq!(read["session_id"], json!(fresh));
        assert!(read["session_missing"].is_null(), "{read}");
    }
    #[tokio::test]
    async fn agent_isolation_disable_fresh_identity_and_receipts() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let other = second(&app).await;
        enable_ability_for_test(&app.store, "shared_default").await;
        enable_ability_for_test(&app.store, "agent-two").await;
        assert_eq!(
            read_api(Extension(other.clone())).await.unwrap().0["settings"]["enabled"],
            false
        );
        let body = config(0, Value::Null, "enable", true);
        let first = configure_api(Extension(app.clone()), Json(body.clone()))
            .await
            .unwrap()
            .0;
        let sid = first["session_id"].as_str().unwrap();
        assert_eq!(
            configure_api(Extension(app.clone()), Json(body))
                .await
                .unwrap()
                .0,
            first
        );
        let second = configure_api(
            Extension(other.clone()),
            Json(config(0, Value::Null, "enable", true)),
        )
        .await
        .unwrap()
        .0;
        assert_ne!(first["session_id"], second["session_id"]);
        let c = json!({"topic_id":"topic","title":"Topic","scope":"Track a goal","entry":{"id":"action","text":"Ask about the goal","state":"open"}});
        let _ = write_api(
            Extension(app.clone()),
            Json(json!({"expected_revision":1,"request_id":"human-note","contribution":c})),
        )
        .await
        .unwrap();
        assert!(other.store.main_chat_state().await.unwrap()["topics"]
            .as_object()
            .unwrap()
            .is_empty());
        let patch = crate::store::session::SessionPatch {
            client_request_id: "rename".into(),
            expected_revision: 0,
            title: Some("Renamed".into()),
            pinned: Some(true),
            settled: None,
            flag_dismissed: None,
            flag_run_id: None,
        };
        assert!(matches!(
            app.store.patch_session(sid, &patch).await.unwrap(),
            crate::store::session::SessionPatchOutcome::Saved(_)
        ));
        assert_eq!(
            read_api(Extension(app.clone())).await.unwrap().0["settings"]["chat_name"],
            "Renamed"
        );
        assert_eq!(
            guidance(&app, "shared_default", sid)
                .await
                .unwrap()
                .as_deref(),
            Some("**Coordinator:**\n\nReview sentinel")
        );
        assert_eq!(
            guidance(&app, "shared_default", "working")
                .await
                .unwrap()
                .map(|text| text.ends_with(":**\n\nContribute sentinel")),
            Some(true)
        );
        let disable = config(2, json!(1), "disable", false);
        assert!(configure_api(Extension(app.clone()), Json(disable.clone()))
            .await
            .is_err());
        let mut stale = disable.clone();
        stale["confirm_deactivation"] = json!(true);
        stale["expected_session_revision"] = json!(0);
        assert!(configure_api(Extension(app.clone()), Json(stale))
            .await
            .is_err());
        assert_eq!(
            app.store.main_chat_state().await.unwrap()["settings"]["enabled"],
            true
        );
        let mut disable = disable;
        disable["confirm_deactivation"] = json!(true);
        let _ = configure_api(Extension(app.clone()), Json(disable.clone()))
            .await
            .unwrap();
        let _ = configure_api(Extension(app.clone()), Json(disable))
            .await
            .unwrap();
        let session = app.store.get(&key("session", sid)).await.unwrap().unwrap();
        assert_eq!(session["main_chat"], false);
        assert_eq!(session["status"], "archived");
        let mut stale_checkpoint = session.clone();
        stale_checkpoint["main_chat"] = json!(true);
        app.store
            .put(&key("session", sid), &stale_checkpoint)
            .await
            .unwrap();
        assert_eq!(
            app.store.get(&key("session", sid)).await.unwrap().unwrap()["main_chat"],
            false
        );
        assert!(app.store.main_chat_state().await.unwrap()["session_id"].is_null());
        assert!(guidance(&app, "shared_default", sid)
            .await
            .unwrap()
            .is_none());
        let _ = write_api(
            Extension(app.clone()),
            Json(json!({"expected_revision":3,"request_id":"disabled-note","contribution":c})),
        )
        .await
        .unwrap();
        let enabled = configure_api(
            Extension(app.clone()),
            Json(config(4, Value::Null, "reenable", true)),
        )
        .await
        .unwrap()
        .0;
        assert_ne!(enabled["session_id"], sid);
        assert_eq!(
            app.store.main_chat_state().await.unwrap()["notes_version"],
            2
        );
        let lifecycle = crate::store::session::SessionLifecycle {
            client_request_id: "demoted-delete".into(),
            expected_revision: 2,
        };
        assert!(matches!(
            app.store
                .lifecycle_session(sid, &lifecycle, false)
                .await
                .unwrap(),
            crate::store::session::SessionPatchOutcome::Saved(_)
        ));
        let active = enabled["session_id"].as_str().unwrap();
        assert!(matches!(
            app.store
                .lifecycle_session(
                    active,
                    &crate::store::session::SessionLifecycle {
                        client_request_id: "protected".into(),
                        expected_revision: 0
                    },
                    false
                )
                .await
                .unwrap(),
            crate::store::session::SessionPatchOutcome::Conflict(_)
        ));
    }
    #[tokio::test]
    async fn agent_authority_and_live_override_clear() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let other = second(&app).await;
        enable_ability_for_test(&app.store, "shared_default").await;
        enable_ability_for_test(&app.store, "agent-two").await;
        let guest = app.store.create_guest_account().await.unwrap();
        let identity = json!({"_user_id":guest["user_id"]});
        assert!(agent_scope(&app, &identity, "agent-two", true)
            .await
            .is_err());
        assert!(agent_scope(&app, &identity, "agent-two", false)
            .await
            .is_err());
        assert!(
            agent_scope(&app, &json!({"_user_id":"admin"}), "agent-two", true)
                .await
                .is_ok()
        );
        let _ = configure_api(
            Extension(other.clone()),
            Json(config(0, Value::Null, "enable", true)),
        )
        .await
        .unwrap();
        let mut updated = config(1, json!(0), "override", true);
        updated["skill_overrides"] = json!({"contribute":"Updated sentinel","review":null});
        let _ = configure_api(Extension(other.clone()), Json(updated))
            .await
            .unwrap();
        assert_eq!(
            guidance(&other, "agent-two", "working")
                .await
                .unwrap()
                .map(|text| text.ends_with(":**\n\nUpdated sentinel")),
            Some(true)
        );
        assert!(
            app.store.main_chat_state().await.unwrap()["skill_overrides"]["contribute"].is_null()
        );
        // Without an override, the Main Chat session receives main_chat.json's Main Chat
        // prompt with the agent's names filled in.
        let state = other.store.main_chat_state().await.unwrap();
        let main = state["session_id"].as_str().unwrap().to_owned();
        let prompt = guidance(&other, "agent-two", &main).await.unwrap().unwrap();
        assert_eq!(prompt, webagent_chat::main_chat::guidance(&state, "review"));
        assert!(!prompt.contains("{chat}") && !prompt.contains("{notes}"));
        assert!(tool_state(&other, &main).await.is_ok());
    }

    /// #432: an appointed agent administrator (member with agent_administrator) of an ordinary
    /// owner's agent may open the agent's Main Chat while the owner is active, is refused once
    /// the owner is suspended (neither manage nor use admits), and is served again after the
    /// owner is reactivated.
    #[tokio::test]
    async fn an_appointed_administrator_cannot_use_main_chat_while_the_owner_is_suspended() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let account = |name: &'static str| {
            let app = app.clone();
            async move {
                let id = app
                    .store
                    .create_user_account(name, "fixture-only-password-hash")
                    .await
                    .unwrap()["user_id"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                app.store
                    .update_account_access(&id, 1, crate::access::AccountStatus::Active, "free")
                    .await
                    .unwrap();
                id
            }
        };
        let owner = account("main_chat_owner").await;
        let manager = account("main_chat_manager").await;
        let Json(created) = crate::agents_api::create_agent(
            crate::State(app.clone()),
            Extension(json!({"_user_id":owner})),
            Json(crate::agents_api::NewAgent {
                client_request_id: "main-chat-agent".into(),
                name: "Main chat agent".into(),
                description: None,
            }),
        )
        .await
        .unwrap();
        let agent = created["id"].as_str().unwrap().to_owned();
        app.store
            .assign_agent_membership(
                &owner,
                &manager,
                &agent,
                crate::access::Relationship::Member,
                true,
                0,
            )
            .await
            .unwrap();
        let set_owner = |status: crate::access::AccountStatus| {
            let (app, owner) = (app.clone(), owner.clone());
            async move {
                let revision = app.store.account_by_id(&owner).await.unwrap().unwrap()
                    ["access_revision"]
                    .as_u64()
                    .unwrap();
                app.store
                    .update_account_access(&owner, revision, status, "free")
                    .await
                    .unwrap();
            }
        };
        let read = || {
            let (app, manager, agent) = (app.clone(), manager.clone(), agent.clone());
            async move {
                agent_read(
                    Extension(app),
                    Extension(json!({"_user_id":manager})),
                    Path(agent),
                )
                .await
            }
        };
        let served = read().await;
        assert!(served.is_ok(), "{:?}", served.err().map(|e| e.1));
        set_owner(crate::access::AccountStatus::Suspended).await;
        assert_eq!(read().await.err().map(|e| e.0), Some(StatusCode::FORBIDDEN));
        set_owner(crate::access::AccountStatus::Active).await;
        assert!(read().await.is_ok());
    }
    #[tokio::test]
    async fn ability_off_hides_notes_and_refuses_people_and_tool_changes() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        enable_ability_for_test(&app.store, "shared_default").await;
        let mut first = config(0, Value::Null, "enable", true);
        first["settings"]["write_mode"] = json!("every_write");
        let enabled = configure_api(Extension(app.clone()), Json(first))
            .await
            .unwrap()
            .0;
        let sid = enabled["session_id"].as_str().unwrap().to_owned();
        let c = json!({"topic_id":"goal","title":"Goal","scope":"Track deployment blockers","entry":{"id":"next","text":"Review the blocker","state":"open"}});
        write_api(
            Extension(app.clone()),
            Json(json!({"expected_revision":1,"request_id":"human-note","contribution":c})),
        )
        .await
        .unwrap();
        let agent_contribution: Contribution = serde_json::from_value(json!({"topic_id":"goal","title":"Goal","scope":"Track deployment blockers","entry":{"id":"agent-next","text":"Agent step","state":"open"}})).unwrap();
        let state = app.store.main_chat_state().await.unwrap();
        app.store
            .main_chat_change(
                state["revision"].as_u64().unwrap(),
                "seed-proposal",
                "seed-proposal",
                vec![],
                |s| {
                    contribute(
                        s,
                        &agent_contribution,
                        "agent-session",
                        "seed-proposal",
                        false,
                    )
                },
            )
            .await
            .unwrap();
        let state = app.store.main_chat_state().await.unwrap();
        let proposal_id = state["proposals"]
            .as_object()
            .unwrap()
            .keys()
            .next()
            .unwrap()
            .clone();
        disable_ability_for_test(&app.store, "shared_default").await;
        // A manager's GET returns only the status object; the archived chat and kept notes stay stored.
        let read = agent_read(
            Extension(app.clone()),
            Extension(json!({"_user_id":"admin"})),
            Path("shared_default".into()),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(
            read,
            json!({"agent_id":"shared_default","can_manage":true,"ability_enabled":false})
        );
        // A member with agent access gets the same off status, without manager rights.
        let account = app
            .store
            .create_user_account("off-member", "fixture-long-password-hash")
            .await
            .unwrap();
        let member = account["user_id"].as_str().unwrap().to_owned();
        app.store
            .update_account_access(&member, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        app.store
            .set_agent_membership(
                &member,
                "shared_default",
                crate::access::Relationship::Member,
                0,
            )
            .await
            .unwrap();
        let member_read = agent_read(
            Extension(app.clone()),
            Extension(json!({"_user_id":member})),
            Path("shared_default".into()),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(
            member_read,
            json!({"agent_id":"shared_default","can_manage":false,"ability_enabled":false})
        );
        let state = app.store.main_chat_state().await.unwrap();
        let revision = state["revision"].as_u64().unwrap();
        assert_eq!(state["settings"]["enabled"], false);
        assert!(state["topics"]["goal"].is_object(), "{state}");
        let refused = agent_write(
            Extension(app.clone()),
            Extension(json!({"_user_id":"admin"})),
            Path("shared_default".into()),
            Json(json!({"expected_revision":revision,"request_id":"off-write","contribution":c})),
        )
        .await
        .unwrap_err();
        assert_eq!(
            (refused.0, refused.1.as_str()),
            (StatusCode::FORBIDDEN, "Main Notes is off for this agent")
        );
        let refused = agent_decide(
            Extension(app.clone()),
            Extension(json!({"_user_id":"admin"})),
            Path(("shared_default".into(), proposal_id.clone())),
            Json(json!({"expected_revision":revision,"request_id":"off-decide","approve":true})),
        )
        .await
        .unwrap_err();
        assert_eq!(
            (refused.0, refused.1.as_str()),
            (StatusCode::FORBIDDEN, "Main Notes is off for this agent")
        );
        let refused = agent_delete_topic(
            Extension(app.clone()),
            Extension(json!({"_user_id":"admin"})),
            Path(("shared_default".into(), "goal".into())),
            Json(json!({"expected_revision":revision,"request_id":"off-delete"})),
        )
        .await
        .unwrap_err();
        assert_eq!(
            (refused.0, refused.1.as_str()),
            (StatusCode::FORBIDDEN, "Main Notes is off for this agent")
        );
        let session_revision = state["session_metadata_revision"].clone();
        let refused = agent_configure(
            Extension(app.clone()),
            Extension(json!({"_user_id":"admin"})),
            Path("shared_default".into()),
            Json(config(revision, session_revision, "off-enable", true)),
        )
        .await
        .unwrap_err();
        assert_eq!(
            (refused.0, refused.1.as_str()),
            (StatusCode::FORBIDDEN, "Main Notes is off for this agent")
        );
        // Another active chat of the agent is refused the Notes tools while the ability is off.
        app.store
            .put(
                &key("session", "off-chat"),
                &json!({"id":"off-chat","agent_id":"shared_default","title":"Off chat","status":"active"}),
            )
            .await
            .unwrap();
        assert!(tool_state(&app, "off-chat")
            .await
            .unwrap_err()
            .to_string()
            .contains("Main Notes is off for this agent"));
        assert!(tool_contribute(
            &app,
            "off-chat",
            revision,
            "off-tool",
            "fp",
            agent_contribution.clone()
        )
        .await
        .unwrap_err()
        .to_string()
        .contains("Main Notes is off for this agent"));
        let kept = app.store.main_chat_state().await.unwrap();
        assert_eq!(kept["revision"], revision);
        assert!(kept["topics"]["goal"].is_object(), "{kept}");
        assert_eq!(kept["proposals"][proposal_id.as_str()]["status"], "pending");
        // Turning the ability back on restores the saved notes and allows writes again.
        enable_ability_for_test(&app.store, "shared_default").await;
        let read = agent_read(
            Extension(app.clone()),
            Extension(json!({"_user_id":"admin"})),
            Path("shared_default".into()),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(read["ability_enabled"], json!(true));
        assert!(read["topics"]["goal"].is_object(), "{read}");
        assert_eq!(read["proposals"][proposal_id.as_str()]["status"], "pending");
        let revision = app.store.main_chat_state().await.unwrap()["revision"]
            .as_u64()
            .unwrap();
        let write = agent_write(
            Extension(app.clone()),
            Extension(json!({"_user_id":"admin"})),
            Path("shared_default".into()),
            Json(
                json!({"expected_revision":revision,"request_id":"on-write","contribution":{
                "topic_id":"goal","title":"Goal","scope":"Track deployment blockers",
                "entry":{"id":"next","text":"Review the blocker","state":"done"}}}),
            ),
        )
        .await;
        assert!(write.is_ok(), "{:?}", write.err().map(|e| e.1));
    }
}
