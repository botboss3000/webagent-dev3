//! Agent API composition: neighbors validate their settings; Agents owns identity/revisions/SQL.
use crate::access::Principal;
use crate::model_selection::ModelSelectionStoreExt;
use crate::store::storage_limits::StorageUsageStoreExt;
use crate::store::StoreRootExt;
use crate::{Api, ApiError, App, State};
use axum::{
    extract::{Path, Query},
    http::StatusCode,
    routing::{get, post},
    Extension, Json, Router,
};
use serde_json::{json, Value};
use webagent_access_host_storage::AccessPolicyStore;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_access_host_storage::CapabilityStore;
use webagent_accounts_host::AccountsStore;
use webagent_agents_host_storage::{AgentStorageStoreExt, Recheck};
use webagent_app_models::ModelsAppExt;
use webagent_models::catalog_switch::CatalogBlocked;
use webagent_storage::agent_short_names;
#[path = "own_accounts.rs"]
mod own_accounts;
#[path = "bridge.rs"]
mod super_bridge;
async fn principal(app: &App, identity: &Value) -> Result<Principal, ApiError> {
    let account = app
        .store
        .account_by_id(identity["_user_id"].as_str().unwrap_or(""))
        .await?
        .ok_or_else(denied)?;
    let caller = Principal::from_account(&account)?;
    if !caller.active() {
        return Err(denied());
    }
    Ok(caller)
}
/// Only the app's own accounts own agents, never a guest or the account of a client's group.
async fn may_own_agents(app: &App, caller: &Principal) -> Result<bool, ApiError> {
    Ok(caller.role != crate::access::Role::Guest
        && app
            .store
            .accounts_repository()
            .account_exists(&caller.user_id)
            .await?)
}
fn denied() -> ApiError {
    ApiError(
        StatusCode::FORBIDDEN,
        "Agent or model administration unavailable".into(),
    )
}
async fn authority(
    app: &App,
    identity: &Value,
    agent: &str,
    write: bool,
) -> Result<Value, ApiError> {
    let caller = principal(app, identity).await?;
    let rights = app
        .store
        .agent_authority(&caller.user_id, agent)
        .await
        .map_err(|_| denied())?;
    if if write {
        rights["can_manage"] != true
    } else {
        rights["can_manage"] != true
            && !app
                .store
                .live_access(&caller.user_id, agent)
                .await
                .is_ok_and(|a| a.admitted())
    } {
        return Err(denied());
    }
    Ok(rights)
}
async fn agent_metadata(store: &crate::store::Store, agent: &str) -> anyhow::Result<Value> {
    let blob: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
        .bind(agent)
        .fetch_one(&store.agent_pool)
        .await?;
    store.unseal_agent(&blob)
}
pub(crate) async fn status_value(
    store: &crate::store::Store,
    agent: &str,
) -> anyhow::Result<Value> {
    webagent_agents::repository::Repository::new(&store.agent_pool, agent, (store))?
        .status()
        .await
}
/// The agent's voice output setting; Media's voice routes read it per request.
pub(crate) async fn voice_output(
    store: &crate::store::Store,
    agent: &str,
) -> anyhow::Result<webagent_media::speech::VoiceOutput> {
    let view = store.for_agent(agent).await?;
    let metadata = agent_metadata(&view, agent).await?;
    Ok(webagent_media::speech::VoiceOutput::from_value(
        &metadata["voice_output"],
    )?)
}
/// Existing mode readers in Chat/Engine use the same encrypted metadata and defaults.
pub(crate) async fn modes_config(
    store: &crate::store::Store,
    agent: &str,
) -> anyhow::Result<Value> {
    let view = store.for_agent(agent).await?;
    webagent_agents::modes::config(&agent_metadata(&view, agent).await?)
}
#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct RosterQuery {
    /// Archived agents the caller owns, instead of the usable roster.
    archived: bool,
}
/// What `caller` may know of an agent the safety check stopped, or None when it is open or not
/// theirs to know: the reason is for its owner and administrators. Nothing is read from the
/// agent's own database, so its name is the last known one.
async fn stopped_agent(
    app: &App,
    caller: &Principal,
    agent: &str,
) -> Result<Option<Value>, ApiError> {
    let owner: Option<String> =
        sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
            .bind(agent)
            .fetch_optional(&app.store.app_pool)
            .await
            .map_err(anyhow::Error::from)?;
    let is_owner = owner.as_deref() == Some(caller.user_id.as_str());
    if !is_owner && !caller.administrator() {
        return Ok(None);
    }
    // A mark that can't be read counts as set.
    let (reason, stopped_at) = match app.store.agent_stop(agent).await {
        Ok(None) => return Ok(None),
        Ok(Some(stop)) => (stop.reason, json!(stop.stopped_at)),
        Err(error) => {
            tracing::warn!(%error, agent, "The stop mark of an agent could not be read");
            ("Its stop mark could not be read".to_owned(), Value::Null)
        }
    };
    let name = webagent_storage::agent_start::last_known_name(
        &app.store.app_pool,
        agent,
        &caller.user_id,
        caller.administrator(),
    )
    .await?;
    let folder = app.store.root.join("agent_data").join(agent);
    let folder_created = tokio::fs::metadata(folder)
        .await
        .and_then(|found| found.created())
        .ok()
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|since| since.as_secs());
    Ok(Some(
        json!({"id":agent,"name":name,"is_owner":is_owner,"reason":reason,"stopped_at":stopped_at,
        "folder_created_at":folder_created,"can_check":caller.administrator()}),
    ))
}
/// Report each agent a start stopped in the issue tracker, by its ID and the fixed reason
/// alone; also those of a start that ended before it could.
pub(crate) async fn report_stopped(store: &crate::store::Store) -> anyhow::Result<()> {
    use webagent_issue_reporting::{Detected, Issues, Open};
    let stopped = webagent_storage::agent_start::unreported(&store.app_pool).await?;
    if stopped.is_empty() {
        return Ok(());
    }
    let tracker = Issues::open(&store.root).await?;
    for found in &stopped {
        let agent = &found.agent;
        // A second one is an entry of its own: an entry's priority stays as it was filed.
        let place = if found.another {
            format!(
                "agent {agent} stopped at start: second agent in 7 days, look for a common cause"
            )
        } else {
            format!("agent {agent} stopped at start")
        };
        let evidence = format!(
            "The safety check at start refused the database of agent {agent} twice and stopped the \
             agent: {}. The app started without it. An administrator can press Check again on its page.",
            found.reason
        );
        tracker
            .file_detected(
                &Detected {
                    source: "the safety check at start",
                    feature: "Agents",
                    kind: "bug",
                    priority: if found.another { "high" } else { "normal" },
                    place: &place,
                    cause: "",
                    evidence: &evidence,
                    meta: &json!({"agent_id": agent}),
                    open: Open::AtOnce,
                    sighting: "",
                },
                "",
                "system",
            )
            .await?;
        webagent_storage::agent_start::reported(&store.app_pool, found).await?;
    }
    Ok(())
}
// AGENT-DISCOVERY: list only agents the caller can use or explicitly administer.
async fn agents(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Query(query): Query<RosterQuery>,
) -> Api {
    let caller = principal(&app, &identity).await?;
    // Widgets and agent browsers learn nothing about stopped agents.
    let restricted = webagent_access::identity::CredentialKind::restricted_document(&identity);
    let mut values = Vec::new();
    let mut stopped = Vec::new();
    for id in app.store.agent_ids().await? {
        let Ok(rights) = authority(&app, &identity, &id, false).await else {
            // A stopped agent answers no question about access.
            if !restricted {
                stopped.extend(stopped_agent(&app, &caller, &id).await?);
            }
            continue;
        };
        let view = match app.store.for_agent(&id).await {
            Err(error) if webagent_storage::agent_stop::is_stopped(&error) => {
                if !restricted {
                    stopped.extend(stopped_agent(&app, &caller, &id).await?);
                }
                continue;
            }
            view => view?,
        };
        let mut value =
            webagent_agents::repository::Repository::new(&view.agent_pool, &id, (&view))?
                .summary()
                .await?;
        if webagent_agents::archived(&value) != query.archived
            || (query.archived && rights["owner_id"] != caller.user_id.as_str())
        {
            continue;
        }
        // The Designer agent is used only from the Chat designer: listed only for those who manage it.
        if !crate::api::designer::listed(
            webagent_configuration::designer::assigned().as_deref(),
            &id,
            rights["can_manage"] == true,
        ) {
            continue;
        }
        value["can_manage"] = rights["can_manage"].clone();
        // What the links to the agent and its pages are made of.
        let called = value["name"].as_str().unwrap_or_default();
        value["short_name"] =
            json!(agent_short_names::ensure(&app.store.app_pool, &id, called).await?);
        // The owner's own pages (Dashboard) show only to the owner and administrators.
        value["is_owner"] = json!(rights["owner_id"] == caller.user_id.as_str());
        // Browser Control on for this person here: the agent's Browser page shows.
        value["browser_control"] = json!(
            !restricted
                && webagent_browser_relay::available(&app.store, &caller.user_id, &id)
                    .await
                    .unwrap_or(false)
        );
        values.push(value);
    }
    // Even a caller with no memberships can create their first owned agent.
    Ok(Json(
        json!({"agents":values,"stopped":stopped,"caller_id":caller.user_id,"can_create_agent":may_own_agents(&app, &caller).await?}),
    ))
}

// IDENTITY-WRITE: identity and named execution modes; tenant authority and revision fence edits.
async fn identity_get(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    let rights = authority(&app, &identity, &id, true).await?;
    let store = app.store.for_agent(&id).await?;
    let owned = webagent_agents::repository::Repository::new(&store.agent_pool, &id, (&store))?
        .identity()
        .await?;
    let metadata = agent_metadata(&store, &id).await?;
    let config = webagent_agents::modes::config(&metadata)?;
    // Where a new chat's mode comes from besides this agent's saved default (Identity page).
    let (own_chat_mode, app_mode) =
        crate::chat_config::mode_sources(&app.store, &app.chat_preferences_path, &id).await?;
    let defaults = crate::context_compaction::Config::read(&app.compaction_config_path)?;
    let override_settings = crate::context_compaction::agent_thresholds((&store), &id).await?;
    // Keep Identity readable if a later app-default edit invalidates an override.
    let effective = override_settings
        .clone()
        .unwrap_or_else(|| crate::context_compaction::AgentThresholds::from_defaults(&defaults));
    // Each model's trigger, ceiling, output allowance, cache timeout and summarizer are its
    // Model page row; Identity keeps only the agent-wide settings.
    let compaction_valid = effective.planning(&defaults).is_ok();
    let tool_output_defaults = crate::tool_output::Policy::live()?;
    let tool_output_override = crate::tool_output::agent_override((&store), &id).await?;
    let tool_output_overridden = tool_output_override.is_some();
    let tool_output_policy = match tool_output_override {
        Some(value) => serde_json::from_value::<crate::tool_output::Policy>(value)
            .map_err(anyhow::Error::from)?,
        None => tool_output_defaults.clone(),
    };
    tool_output_policy.validate()?;
    let tool_output_eligible_tools = crate::tool_output::eligible_tools();
    let settings = crate::gate_controls::agent_visibility((&store), &id).await?;
    let closing = crate::gate_controls::agent_closing((&store), &id).await?;
    let manager = crate::manager::config::incoming(&store, &id).await?;
    let secret_guard = {
        let blob: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
            .bind(&id)
            .fetch_one(&store.agent_pool)
            .await
            .map_err(anyhow::Error::from)?;
        webagent_access::secret_guard::Settings::from_metadata(&store.unseal(&blob)?).to_value()
    };
    let closing_protocol = crate::gate_registry::closing_config()?;
    let voice_output = voice_output(&store, &id).await?;
    let guests = if rights["can_manage"] == true {
        new_guests(&app, &id).await
    } else {
        Value::Null
    };
    let called = owned["name"].as_str().unwrap_or_default();
    let short_name = agent_short_names::ensure(&app.store.app_pool, &id, called).await?;
    // The default publishing guidance, which an agent's own guidance replaces.
    Ok(Json(
        json!({"member_access":store.access_repository().member_access(&id).await?,"owner_limits":owner_limits(&app,identity["_user_id"].as_str().unwrap_or(""),&id).await,"visitor_messages":visitor_messages(&app,identity["_user_id"].as_str().unwrap_or(""),&id).await,"new_guests":guests,"capability_levels":store.capability_levels(&id).await?,"shared_chat":crate::shared_chat::policy(&store,&id).await?,"manager_incoming_message":manager,"secret_guard":secret_guard,"manager_limits":review_limits(),"closing_message":closing,"voice_output":voice_output.to_value(),"voice_catalog":webagent_media::speech::voice_catalog(),"dictation_cleanup_default":webagent_media::settings::VoiceSettings::live().dictation.editor,"closing_protocol":{"flags":closing_protocol.agent_flags(),"notification_target_words":closing_protocol.notification.target_words},"message_visibility":{"mode":settings.mode},"execution_modes":config["execution_modes"],"default_execution_mode":config["default_execution_mode"],"default_execution_mode_saved":config["default_execution_mode_saved"],"app_default_mode":app_mode,"own_chat_default_mode":own_chat_mode,"id":id,"short_name":short_name,"name":owned["name"],"avatar_color":owned["avatar_color"],"avatar_image":owned["avatar_image"],
        "compaction_thresholds":{"trigger_percent":effective.trigger_percent,"agent_ceiling_tokens":effective.ceiling_tokens,"agent_output_tokens":effective.output_tokens,"tail_percent":effective.tail_percent,"tail_floor_tokens":effective.tail_floor_tokens,"summary_tokens":effective.summary_tokens,"max_summary_bytes":effective.max_summary_bytes,"summary_reserve_bytes":effective.summary_reserve_bytes,"merge_percent":effective.merge_percent,"merge_floor_tokens":effective.merge_floor_tokens,"min_fold_tokens":effective.min_fold_tokens,"keep_alive":effective.keep_alive},
        "compaction_defaults":{"trigger_tokens":defaults.trigger_tokens,"trigger_percent":webagent_models::compaction::DEFAULT_TRIGGER_PERCENT,"tail_percent":defaults.tail_percent,"tail_floor_tokens":defaults.tail_floor_tokens,"summary_tokens":defaults.summary_tokens,"max_summary_bytes":defaults.max_summary_bytes,"summary_reserve_bytes":defaults.summary_reserve_bytes,"merge_percent":defaults.merge_percent,"merge_floor_tokens":defaults.merge_floor_tokens,"min_fold_tokens":defaults.min_fold_tokens,"output_tokens":defaults.output_tokens,"ceiling_tokens":defaults.ceiling(),"summarizer":defaults.summarizer},
        "tool_result_deduplication":crate::tool_output::dedup_policy((&store),&id).await?,"tool_output_policy":tool_output_policy,"tool_output_defaults":tool_output_defaults,
        "tool_output_overridden":tool_output_overridden,"tool_output_eligible_tools":tool_output_eligible_tools,
        "compaction_overridden":override_settings.is_some(),"compaction_valid":compaction_valid,
        "description":owned["description"],"revision":owned["revision"],
        "admin_contact_email":metadata["admin_contact_email"].as_str().unwrap_or(""),
        "models":store.agent_model_catalog(&id).await.map_or(Value::Null, |catalog| models_view(&catalog, &id)),
        "private":crate::access::membership::private(&id),"can_manage":rights["can_manage"]}),
    ))
}
/// The agent's text model and its backups by entry id and upstream model (#276), so
/// `get_agent` shows what the agent runs on; null when no roster is saved.
fn models_view(catalog: &webagent_models::model_selection::Catalog, agent: &str) -> Value {
    let Some(roster) = catalog.agent_models.get(agent) else {
        return Value::Null;
    };
    let model = |entry: &str| json!({"entry_id":entry,"model":catalog.entries.get(entry).map(|e| e.upstream_model.as_str())});
    let text = roster
        .roles
        .get(&webagent_models::model_selection::ModelRole::Standard)
        .map(|role| role.entry_id.as_str());
    let backups: Vec<Value> = text
        .and_then(|entry| roster.aliases.get(entry))
        .into_iter()
        .flatten()
        .map(|entry| model(entry))
        .collect();
    json!({"text":text.map(model),"text_backups":backups,"mode_models":roster.mode_models})
}
#[cfg(test)]
mod models_view_tests {
    use serde_json::json;

    #[test]
    fn the_text_model_and_its_backups_are_named() {
        let catalog: webagent_models::model_selection::Catalog = serde_json::from_value(json!({
            "revision":1,"connections":{},"entries":{},
            "agent_models":{"a1":{"revision":1,"agent_id":"a1","owner_id":"u","entry_ids":["e1","e2"],
                "roles":{"standard":{"entry_id":"e1"}},"aliases":{"e1":["e2"]}}}}))
        .expect("catalog");
        let view = super::models_view(&catalog, "a1");
        assert_eq!(view["text"]["entry_id"], "e1");
        assert_eq!(view["text_backups"][0]["entry_id"], "e2");
        assert!(super::models_view(&catalog, "other").is_null());
    }
}
/// Identity fields that hold one composer setting each (the configuration composer).
pub(crate) const IDENTITY_SETTINGS: [&str; 7] = [
    "default_execution_mode",
    "compaction_thresholds",
    "tool_output_policy",
    "voice_output",
    "shared_chat",
    "member_access",
    "message_visibility",
];
/// The agent's guest rules for its managers on Members & access (`docs/person-limits.md`, "Guest
/// limits"): new guests per day with the owner's plan ceiling (`plan_limit`, none on an
/// administrator's agent) and the agent's own number (`own_limit`), how many it admitted in the
/// last 24 hours (counted from the guest creation log; counts only, no visitor detail) and the
/// days its guest chats are kept; null when the agent takes no guests or its rules or the log
/// are unreadable.
async fn new_guests(app: &App, agent: &str) -> Value {
    let Ok(Some(target)) = crate::api::embed::guest_target(app, agent, false).await else {
        return Value::Null;
    };
    let Some(limits) = app
        .store
        .read_access_policy()
        .and_then(|policy| webagent_accounts::RequestLimits::from_policy(&policy))
        .ok()
    else {
        return Value::Null;
    };
    let Ok(today) = app
        .store
        .accounts_repository()
        .guests_admitted(agent, crate::now())
        .await
    else {
        return Value::Null;
    };
    json!({"per_day":target.daily_cap(&limits),"plan_limit":target.tier_ceiling,"own_limit":target.own_cap,
        "last_24_hours":today,"retention_days":target.retention_days,
        "archive_days":limits.guest_archive_days})
}
/// The agent owner's tier limits on people and visitors, read through `caller`'s access
/// (`None`: owner or tier unreadable).
async fn owner_limits(app: &App, caller: &str, agent: &str) -> Option<crate::access::OwnerLimits> {
    app.store
        .live_access(caller, agent)
        .await
        .ok()?
        .owner_tier
        .map(|tier| tier.owner_limits)
}
/// The messages a visitor of `agent` may send in 24 hours (`now`; null: no limit), and, for the
/// owner and administrators of the app alone, whether the owner is `paying`, whose own number
/// then replaces the plan's. Null when unreadable.
async fn visitor_messages(app: &App, caller: &str, agent: &str) -> Value {
    let Ok(access) = app.store.live_access(caller, agent).await else {
        return Value::Null;
    };
    let Ok(levels) = app.store.capability_levels(agent).await else {
        return Value::Null;
    };
    let Some(level) = levels.levels.get("visitor") else {
        return Value::Null;
    };
    let paying = access.owner_catalog.paying;
    let told = caller == access.agent_owner_id || access.principal.administrator();
    // The owner's plan, whoever looks: an administrator's own limits are none.
    let plan = access.owner_tier.map(|tier| tier.owner_limits);
    let now =
        crate::access::run_limits::turn_windows(level, &plan.unwrap_or_default(), paying)[0].0;
    let mut shown = json!({"now":now});
    if told {
        shown["paying"] = json!(paying);
    }
    shown
}
/// The identity view, as `GET /agents/{id}/identity` returns it.
pub(crate) async fn identity(app: App, caller: Value, id: String) -> Api {
    identity_get(State(app), Extension(caller), Path(id)).await
}
/// An identity update, as `PUT /agents/{id}/identity` takes it.
pub(crate) async fn update_identity(app: App, caller: Value, id: String, body: Value) -> Api {
    let body = serde_json::from_value(body).map_err(|_| crate::bad("Invalid agent setting"))?;
    identity_put(State(app), Extension(caller), Path(id), Json(body)).await
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct IdentityUpdate {
    member_access: Option<crate::access::membership::MemberAccess>,
    /// The secret guard's settings (`webagent_access::secret_guard::Settings`).
    secret_guard: Option<Value>,
    tool_result_deduplication: Option<crate::tool_output::DedupPolicy>,
    revision: i64,
    shared_chat: Option<crate::shared_chat::SharedChatPolicy>,
    name: Option<String>,
    description: Option<String>,
    /// The chosen avatar colour, as `#RRGGBB`.
    avatar_color: Option<String>,
    /// The link of one of this agent's chat pictures, or of an app picture. Blank clears it.
    avatar_image: Option<String>,
    /// Blank clears it.
    admin_contact_email: Option<String>,
    execution_modes: Option<Value>,
    default_execution_mode: Option<String>,
    message_visibility: Option<crate::gate_controls::AgentVisibility>,
    closing_message: Option<crate::gate_controls::AgentClosing>,
    voice_output: Option<Value>,
    compaction_thresholds: Option<crate::context_compaction::AgentThresholds>,
    manager_incoming_message: Option<crate::manager::config::IncomingMessage>,
    tool_output_policy: Option<crate::tool_output::Policy>,
    reset_tool_output_policy: Option<bool>,
    /// Drop the agent's compaction override so the app defaults apply again.
    reset_compaction_thresholds: Option<bool>,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct TrialTurn {
    from: TrialSpeaker,
    text: String,
}
#[derive(serde::Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum TrialSpeaker {
    Visitor,
    Agent,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct TrialMessage {
    /// As typed in the settings, saved or not.
    criteria: String,
    message: String,
    /// The limits as typed, saved or not.
    #[serde(default)]
    limits: webagent_manager::limits::Chosen,
    /// The approved conversation before it, oldest first.
    #[serde(default)]
    earlier: Vec<TrialTurn>,
}
/// What the agent's reviewer would decide about a message, without a chat; nothing is stored.
async fn try_review(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<TrialMessage>,
) -> Api {
    use webagent_manager::incoming_message::{shortened, Earlier, EARLIER_EACH};
    authority(&app, &identity, &id, true).await?;
    if body.criteria.trim().is_empty() || body.criteria.len() > 8192 {
        return Err(crate::bad(
            "Write an acceptance prompt of at most 8192 bytes first",
        ));
    }
    if body.message.trim().is_empty() || body.message.len() > 65536 {
        return Err(crate::bad("Write a message of at most 65536 bytes to test"));
    }
    if body.earlier.len() > 2 * EARLIER_EACH || body.earlier.iter().any(|t| t.text.len() > 65536) {
        return Err(crate::bad(
            "The conversation before the message is too long",
        ));
    }
    let app_limits = webagent_manager::decision_settings::Settings::live();
    body.limits
        .check(&app_limits)
        .map_err(|error| crate::bad(&error.to_string()))?;
    let user = identity["_user_id"].as_str().unwrap_or_default();
    // The saved limit: the typed one must not lift itself.
    let saved = crate::manager::config::incoming(&app.store, &id).await?;
    // Each asks the agent's review model.
    let allowed = app.login_attempts.hit_shared(
        format!("trial-review:{id}:{user}"),
        saved.limits.applied(&app_limits).tests_per_day,
        86_400,
        webagent_host_core::now(),
    );
    if !allowed.await {
        return Err(ApiError(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many test messages today. Try again tomorrow.".into(),
        ));
    }
    let earlier = body.earlier.into_iter().map(|turn| {
        let agent = turn.from == TrialSpeaker::Agent;
        let text = shortened(agent, &turn.text);
        Earlier { agent, text }
    });
    let trial = crate::manager::Trial {
        criteria: body.criteria,
        limits: body.limits,
        message: body.message,
        earlier: earlier.collect(),
    };
    Ok(Json(
        match crate::manager::try_message(&app, user, &id, trial).await? {
            Ok((verdict, decision)) => json!({"verdict":verdict,"decision":decision}),
            Err(reason) => json!({"verdict":null,"failure":reason}),
        },
    ))
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewsPage {
    /// The last row of the page before (`next`).
    before: Option<i64>,
}
/// The counts of the agent's reviewed messages and one page of the refused and failed ones.
async fn reviews(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Query(page): Query<ReviewsPage>,
) -> Api {
    authority(&app, &identity, &id, true).await?;
    let user = identity["_user_id"].as_str().unwrap_or_default();
    Ok(Json(
        crate::manager::outcomes::list(&app, user, &id, page.before).await?,
    ))
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewMark {
    wrong: bool,
}
/// Marks a refusal as wrong, or takes the mark back. The message itself stays refused.
async fn mark_review(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path((id, row)): Path<(String, i64)>,
    Json(body): Json<ReviewMark>,
) -> Api {
    authority(&app, &identity, &id, true).await?;
    let user = identity["_user_id"].as_str().unwrap_or_default();
    if !crate::manager::outcomes::mark(&app, user, &id, row, body.wrong).await? {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            "This refused message is no longer on the list. Load the list again.".into(),
        ));
    }
    Ok(Json(json!({"id":row,"wrong":body.wrong})))
}
/// The app's limits of message review for the settings page: what an empty one means, and the most.
fn review_limits() -> Value {
    let settings = webagent_manager::decision_settings::Settings::live();
    json!({"defaults":settings.limits,"most":settings.most})
}
/// Whether `link` may be this agent's avatar: no picture, one kept with the agent, or the app's.
fn avatar_link_ok(agent: &str, link: &str) -> bool {
    link.is_empty()
        || webagent_webapp::chat_images::link_ok(link)
            && (link.starts_with("/web/") || link.starts_with(&format!("/chat-images/{agent}/")))
}
async fn identity_put(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<IdentityUpdate>,
) -> Api {
    app.store
        .check_agent_folder(&id)
        .await?
        .map_err(|message| ApiError(StatusCode::PAYLOAD_TOO_LARGE, message))?;
    if body.tool_output_policy.is_some() && body.reset_tool_output_policy.is_some() {
        return Err(crate::bad("Set a tool output policy or reset it, not both"));
    }
    if body.compaction_thresholds.is_some() && body.reset_compaction_thresholds.is_some() {
        return Err(crate::bad(
            "Set compaction thresholds or reset them, not both",
        ));
    }
    if let Some(policy) = body.tool_output_policy.as_ref() {
        policy
            .validate()
            .map_err(|_| crate::bad("Invalid tool output retention policy"))?;
    }
    if body.revision < 0
        || (body.name.is_none()
            && body.description.is_none()
            && body.avatar_color.is_none()
            && body.avatar_image.is_none()
            && body.admin_contact_email.is_none()
            && body.execution_modes.is_none()
            && body.default_execution_mode.is_none()
            && body.message_visibility.is_none()
            && body.closing_message.is_none()
            && body.voice_output.is_none()
            && body.compaction_thresholds.is_none()
            && body.reset_compaction_thresholds.is_none()
            && body.manager_incoming_message.is_none()
            && body.tool_output_policy.is_none()
            && body.reset_tool_output_policy.is_none()
            && body.shared_chat.is_none()
            && body.member_access.is_none()
            && body.tool_result_deduplication.is_none()
            && body.secret_guard.is_none())
        || body
            .name
            .as_ref()
            .is_some_and(|s| s.trim().is_empty() || s.len() > 200)
        || body.description.as_ref().is_some_and(|s| s.len() > 2000)
        || body
            .avatar_color
            .as_ref()
            .is_some_and(|s| webagent_agents::avatar::valid_color(s).is_err())
    {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Name must contain 1–200 bytes; description at most 2000 bytes; avatar colour must be #RRGGBB".into(),
        ));
    }
    if body
        .avatar_image
        .as_deref()
        .is_some_and(|link| !avatar_link_ok(&id, link))
    {
        return Err(crate::bad(
            "The avatar picture must be one of this agent's own chat pictures",
        ));
    }
    let _guard = app.gate.lock().await;
    authority(&app, &identity, &id, true).await?;
    let store = app.store.for_agent(&id).await?;
    let blob: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
        .bind(&id)
        .fetch_one(&store.agent_pool)
        .await
        .map_err(anyhow::Error::from)?;
    let mut metadata = store.unseal(&blob)?;
    if let Some(settings) = body.tool_result_deduplication {
        // Preserve legacy tool overrides before replacing only the independently fenced agent policy.
        let tools =
            crate::store::Store::tool_result_overrides(&metadata).map_err(anyhow::Error::from)?;
        metadata["tool_result_deduplication_tools"] = tools;
        metadata["tool_result_deduplication"] =
            serde_json::to_value(settings).map_err(anyhow::Error::from)?;
    }
    if let Some(settings) = body.secret_guard.as_ref() {
        let settings = webagent_access::secret_guard::Settings::parse(settings)
            .map_err(|error| crate::bad(&error.to_string()))?;
        metadata["secret_guard"] = serde_json::to_value(settings).map_err(anyhow::Error::from)?;
    }
    if let Some(settings) = body.shared_chat {
        metadata["shared_chat"] = serde_json::to_value(settings).map_err(anyhow::Error::from)?;
    }
    if let Some(settings) = body.member_access {
        settings
            .validate()
            .map_err(|_| crate::bad("User limits must be whole numbers of at least 1"))?;
        let before = crate::access::membership::MemberAccess::from_metadata(&id, &metadata)?;
        let caller = identity["_user_id"].as_str().unwrap_or("");
        // The built-in Designer answers only its owner's and each person's own hidden chats
        // (docs/designer-agent.md): visitors and the share link stay off.
        if crate::access::membership::private(&id)
            && (settings.visitor_access || settings.share_link)
        {
            return Err(crate::bad(
                "This agent stays private: visitors and the share link cannot be turned on",
            ));
        }
        // A plan with widgets only may still choose Visitors: it lacks only the open app link.
        if settings.share_link
            && !before.share_link
            && !owner_limits(&app, caller, &id)
                .await
                .is_some_and(|limits| limits.allows_public_visitors())
        {
            return Err(crate::conflict(
                "The owner's plan does not include signed-out visitors without a widget",
            ));
        }
        metadata["member_access"] = serde_json::to_value(settings).map_err(anyhow::Error::from)?;
    }
    if let Some(email) = body.admin_contact_email.as_deref() {
        match webagent_agents::admin_contact_email(email).map_err(|e| crate::bad(&e.to_string()))? {
            Some(email) => metadata["admin_contact_email"] = json!(email),
            None => {
                if let Some(fields) = metadata.as_object_mut() {
                    fields.remove("admin_contact_email");
                }
            }
        }
    }
    if let (Some(name), Some(fixed)) = (&body.name, webagent_agents::built_in::fixed_name(&id)) {
        if name.trim() != fixed {
            return Err(crate::bad("This agent keeps its name: builds refer to it"));
        }
    }
    let called_before = match &body.name {
        Some(_) => webagent_agents::repository::Repository::new(&store.agent_pool, &id, (&store))?
            .identity()
            .await?["name"]
            .as_str()
            .map(|name| name.trim().to_owned()),
        None => None,
    };
    let own_update = webagent_agents::IdentityUpdate {
        revision: body.revision,
        name: body.name.clone(),
        description: body.description.clone(),
        avatar_color: body.avatar_color.clone(),
        avatar_image: body.avatar_image.clone(),
        execution_modes: body.execution_modes.clone(),
        default_execution_mode: body.default_execution_mode.clone(),
    };
    own_update
        .apply(&mut metadata)
        .map_err(|e| crate::bad(&e.to_string()))?;
    if let Some(mut thresholds) = body.compaction_thresholds {
        // The Model page owns this switch; Identity saves keep its published value.
        thresholds.fold_when_cache_lost =
            metadata["compaction_thresholds"]["fold_when_cache_lost"] != false;
        let defaults = crate::context_compaction::Config::read(&app.compaction_config_path)?;
        thresholds
            .planning(&defaults)
            .map_err(|_| crate::bad("Invalid compaction settings"))?;
        metadata["compaction_thresholds"] =
            serde_json::to_value(thresholds).map_err(anyhow::Error::from)?;
    } else if body.reset_compaction_thresholds == Some(true) {
        if let Some(fields) = metadata.as_object_mut() {
            fields.remove("compaction_thresholds");
        }
    }
    if let Some(policy) = body.tool_output_policy {
        metadata["tool_output_policy"] =
            serde_json::to_value(policy).map_err(anyhow::Error::from)?;
    } else if body.reset_tool_output_policy == Some(true) {
        if let Some(fields) = metadata.as_object_mut() {
            fields.remove("tool_output_policy");
        }
    }
    if let Some(settings) = body.message_visibility {
        settings
            .validate()
            .map_err(|e| crate::bad(&e.to_string()))?;
        metadata["message_visibility"] =
            serde_json::to_value(settings).map_err(anyhow::Error::from)?;
    }
    if let Some(settings) = body.closing_message {
        settings
            .validate()
            .map_err(|e| crate::bad(&e.to_string()))?;
        metadata["closing_message"] =
            serde_json::to_value(settings).map_err(anyhow::Error::from)?;
    }
    if let Some(settings) = body.voice_output.as_ref() {
        let settings = webagent_media::speech::VoiceOutput::from_value(settings)
            .map_err(|e| crate::bad(&e.to_string()))?;
        metadata["voice_output"] = settings.to_value();
    }
    let manager_prompt = body
        .manager_incoming_message
        .as_ref()
        .map(|settings| settings.criteria.clone());
    if let Some(settings) = body.manager_incoming_message {
        settings
            .validate()
            .and_then(|()| {
                let app_limits = webagent_manager::decision_settings::Settings::live();
                settings.limits.check(&app_limits)
            })
            .map_err(|e| crate::bad(&e.to_string()))?;
        if settings.enabled {
            let mut scoped = app.clone();
            scoped.store = store.clone();
            // Validate the Manager appointment the review runtime (manager/src/runtime.rs)
            // resolves before accepting an enabled gate. Its decision model is optional.
            let mut plan = store
                .agent_model_catalog(&id)
                .await?
                .resolve_role(&id, crate::model_selection::ModelRole::Manager)
                .map_err(|_| {
                    crate::bad(
                        "Assign an authorized Message review text model before enabling incoming-message review",
                    )
                })?;
            scoped.pin_model_plan(&mut plan).await.map_err(|error| {
                crate::bad(
                    CatalogBlocked::in_error(&error)
                        .map_or("System model is unavailable", CatalogBlocked::text),
                )
            })?;
        }
        // The settings are per agent and stay in its encrypted record.
        let next = json!(settings);
        // Prompt edits also withdraw any review pinned to the earlier Identity revision.
        if manager_prompt.is_some() {
            metadata["manager_incoming_message_revision"] = json!(metadata
                ["manager_incoming_message_revision"]
                .as_u64()
                .unwrap_or(0)
                .checked_add(1)
                .ok_or_else(|| crate::bad("Manager settings revision exhausted"))?);
        }
        metadata["manager_incoming_message"] = next;
    }
    let mut transaction = store
        .agent_pool
        .begin()
        .await
        .map_err(anyhow::Error::from)?;
    webagent_agents::repository::Repository::new(&store.agent_pool, &id, (&store))?
        .save_in(
            &mut transaction,
            &own_update,
            &metadata,
            crate::now() as i64,
        )
        .await
        .map_err(|_| crate::conflict("Identity changed; reload before saving"))?;
    transaction.commit().await.map_err(anyhow::Error::from)?;
    if let Some(name) = &own_update.name {
        // The new name is saved; the next start repairs this copy.
        if let Err(error) =
            webagent_storage::agent_start::remember_name(&app.store.app_pool, &id, name.trim())
                .await
        {
            tracing::warn!(%error, agent = %id, "Last known agent name not kept");
        }
    }
    // Another display name makes another short name, which the agent's links are made of.
    let mut links_ended = None;
    if let Some(name) = own_update.name.as_deref().map(str::trim) {
        if called_before.as_deref() != Some(name) {
            let pool = &app.store.app_pool;
            let old = agent_short_names::of_agent(pool, &id).await?;
            match agent_short_names::rename(pool, &id, name).await {
                Ok(now) => links_ended = old.filter(|old| *old != now),
                // The display name is saved; the links go on with the short name they had.
                Err(error) => tracing::warn!(%error, agent = %id, "Short name not renewed"),
            }
        }
    }
    let Json(mut saved) = identity_get(State(app.clone()), Extension(identity), Path(id)).await?;
    if let Some(old) = links_ended {
        saved["links_ended"] = json!(format!(
            "Links with the old short name {old} no longer work: the agent's shared chat link, \
             bookmarks, and the addresses outside assistants connected to. Everyone who used one \
             needs the new one. Chats and website widgets go on."
        ));
    }
    Ok(Json(saved))
}

/// The agent's agent-wide compaction settings as stored (blank values are the app file's),
/// which each model's row must fit.
pub(crate) async fn agent_compaction(
    app: &App,
    id: &str,
) -> anyhow::Result<webagent_models::compaction::AgentCompaction> {
    let store = app.store.for_agent(id).await?;
    Ok(crate::context_compaction::agent_thresholds((&store), id)
        .await?
        .map(|thresholds| thresholds.agent_wide())
        .unwrap_or_default())
}

/// Store the agent-wide compaction settings a Model page Publish carries. Returns the record
/// as it was (null when the agent had none), so a Publish whose roster write fails can
/// restore it.
/// An agent without stored thresholds and with all-blank settings stays without. The caller
/// checks manager authority.
pub(crate) async fn publish_compaction_settings(
    app: &App,
    id: &str,
    settings: &webagent_models::compaction::AgentCompaction,
) -> Result<Value, ApiError> {
    update_compaction_thresholds(app, id, |stored, defaults| {
        let previous = stored.clone();
        let mut thresholds = if stored.is_object() {
            serde_json::from_value(stored.clone()).map_err(anyhow::Error::from)?
        } else if *settings == webagent_models::compaction::AgentCompaction::default() {
            return Ok(previous);
        } else {
            crate::context_compaction::AgentThresholds::from_defaults(defaults)
        };
        thresholds.set_agent_wide(settings, defaults);
        // How the tail and summary fit each model's trigger is a publish check of its row.
        thresholds
            .planning(defaults)
            .map_err(|_| crate::bad("Invalid compaction settings"))?;
        *stored = serde_json::to_value(&thresholds).map_err(anyhow::Error::from)?;
        Ok(previous)
    })
    .await
}

/// Put back the compaction record `publish_compaction_settings` returned.
pub(crate) async fn restore_compaction_thresholds(
    app: &App,
    id: &str,
    previous: Value,
) -> Result<(), ApiError> {
    update_compaction_thresholds(app, id, |stored, _| {
        *stored = previous;
        Ok(())
    })
    .await
}

/// Change one agent's stored compaction thresholds (null when it has none) under the app gate
/// and the agent record's revision; `change` also gets the app file's defaults.
async fn update_compaction_thresholds<T>(
    app: &App,
    id: &str,
    change: impl FnOnce(&mut Value, &crate::context_compaction::Config) -> Result<T, ApiError>,
) -> Result<T, ApiError> {
    let _guard = app.gate.lock().await;
    let store = app.store.for_agent(id).await?;
    let (blob, revision): (Vec<u8>, i64) =
        sqlx::query_as("SELECT metadata,revision FROM agents WHERE id=?")
            .bind(id)
            .fetch_one(&store.agent_pool)
            .await
            .map_err(anyhow::Error::from)?;
    let mut metadata = store.unseal(&blob)?;
    let defaults = crate::context_compaction::Config::read(&app.compaction_config_path)?;
    let mut stored = metadata["compaction_thresholds"].take();
    let result = change(&mut stored, &defaults)?;
    match (metadata.as_object_mut(), stored.is_null()) {
        (Some(fields), true) => {
            fields.remove("compaction_thresholds");
        }
        _ => metadata["compaction_thresholds"] = stored,
    }
    let update = webagent_agents::IdentityUpdate {
        revision,
        name: None,
        description: None,
        avatar_color: None,
        avatar_image: None,
        execution_modes: None,
        default_execution_mode: None,
    };
    let mut transaction = store
        .agent_pool
        .begin()
        .await
        .map_err(anyhow::Error::from)?;
    webagent_agents::repository::Repository::new(&store.agent_pool, id, (&store))?
        .save_in(&mut transaction, &update, &metadata, crate::now() as i64)
        .await
        .map_err(|_| crate::conflict("Agent settings changed; try again"))?;
    transaction.commit().await.map_err(anyhow::Error::from)?;
    Ok(result)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentStatusChange {
    expected_revision: u64,
    status: String,
}
async fn operator(app: &App, identity: &Value, agent: &str) -> Result<(), ApiError> {
    if !app
        .store
        .agent_authority(identity["_user_id"].as_str().unwrap_or(""), agent)
        .await
        .is_ok_and(|rights| rights["can_manage"] == true)
    {
        return Err(ApiError(StatusCode::NOT_FOUND, "Agent not found".into()));
    }
    Ok(())
}
async fn agent_status(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    crate::phase3_api::administrator(&app, &identity).await?;
    operator(&app, &identity, &id).await?;
    let store = app.store.for_agent(&id).await?;
    Ok(Json(status_value(&store, &id).await?))
}
/// Run the full safety check on a stopped agent again. It returns only when it passes; nothing
/// here can start it anyway.
async fn check_stopped_agent(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    crate::phase3_api::administrator(&app, &identity).await?;
    if !app.store.agent_ids().await?.contains(&id) {
        return Err(ApiError(StatusCode::NOT_FOUND, "Agent not found".into()));
    }
    // Runs to its end when the browser stops waiting.
    let checked =
        webagent_boundary::spawn(async move { app.store.recheck_stopped_agent(&id).await })
            .await
            .map_err(anyhow::Error::from)??;
    Ok(Json(match checked {
        Recheck::Open => json!({"open":true}),
        Recheck::Refused(reason) => json!({"open":false,"reason":reason}),
    }))
}
async fn change_agent_status(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<AgentStatusChange>,
) -> Api {
    crate::phase3_api::administrator(&app, &identity).await?;
    operator(&app, &identity, &id).await?;
    if !matches!(body.status.as_str(), "active" | "disabled") {
        return Err(crate::bad("Agent status must be active or disabled"));
    }
    // Runs to its end when the browser or a proxy gives up waiting, so no chat keeps working.
    webagent_boundary::spawn(async move {
        let bridge = super_bridge::Bridge {
            app: &app,
            identity: &identity,
        };
        let service = webagent_agents::service::Service {
            storage: &super_bridge::AgentsPort(&app.store),
            access: &bridge,
            effects: &bridge,
            gate: app.gate.as_ref(),
        };
        service
            .set_status(&id, body.expected_revision, &body.status)
            .await
            .map(Json)
            .map_err(|error| {
                let message = error.to_string();
                if message == "Invalid agent status" {
                    crate::bad(&message)
                } else if message == "Agent revision changed" {
                    crate::conflict("Agent status changed; reload before saving")
                } else if message == webagent_agents::service::DELETION_BEGUN {
                    crate::conflict(&message)
                } else if message == "Agent administration unavailable"
                    || message == "Administrator access required"
                {
                    denied()
                } else if message == "Agent not found" {
                    ApiError(StatusCode::NOT_FOUND, message)
                } else {
                    error.into()
                }
            })
    })
    .await
    .map_err(|error| ApiError::from(anyhow::Error::from(error)))?
}
pub(crate) use webagent_agents::NewAgent;
pub(crate) async fn create_agent(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(body): Json<NewAgent>,
) -> Api {
    let caller = principal(&app, &identity).await?;
    if !may_own_agents(&app, &caller).await? {
        return Err(denied());
    }
    let policy = webagent_files::storage_policy::StoragePolicy::live()
        .map_err(|error| ApiError(StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;
    if let Some(maximum) = policy.max_agents(&caller.tier_id) {
        let owned: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM agent_directory WHERE owner_id=?")
                .bind(&caller.user_id)
                .fetch_one(&app.store.app_pool)
                .await
                .map_err(anyhow::Error::from)?;
        if owned as u64 >= maximum {
            return Err(crate::conflict(&format!(
                "Agent limit reached: your account may own {maximum} agents"
            )));
        }
    }
    body.validate()
        .map_err(|_| crate::bad("Invalid agent fields"))?;
    let bridge = super_bridge::Bridge {
        app: &app,
        identity: &identity,
    };
    let service = webagent_agents::service::Service {
        storage: &super_bridge::AgentsPort(&app.store),
        access: &bridge,
        effects: &bridge,
        gate: app.gate.as_ref(),
    };
    service
        .create(&body, crate::now() as i64)
        .await
        .map(Json)
        .map_err(|error| {
            let message = error.to_string();
            if matches!(
                message.as_str(),
                "Request identifier reused with different input" | "Agent ownership changed"
            ) {
                crate::conflict(&message)
            } else if message == "Agent administration unavailable" {
                denied()
            } else {
                error.into()
            }
        })
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ArchiveChange {
    expected_revision: u64,
}
/// What an archive-view or roster action does to an agent.
enum Change {
    Remove,
    Unarchive,
    Delete,
}
async fn change(app: &App, identity: &Value, id: &str, expected: u64, change: Change) -> Api {
    let bridge = super_bridge::Bridge { app, identity };
    let service = webagent_agents::service::Service {
        storage: &super_bridge::AgentsPort(&app.store),
        access: &bridge,
        effects: &bridge,
        gate: app.gate.as_ref(),
    };
    match change {
        Change::Remove => service.remove(id, expected).await,
        Change::Unarchive => service.set_archived(id, expected, false).await,
        Change::Delete => service.delete(id, expected).await,
    }
    .map(Json)
    .map_err(|error| {
        let message = error.to_string();
        match message.as_str() {
            "Agent revision changed" => crate::conflict("Agent changed; reload and try again"),
            "Agent is already archived"
            | "Agent is not archived"
            | "Archive the agent before deleting it"
            | webagent_agents::service::DELETION_BEGUN => crate::conflict(&message),
            "A built-in agent cannot be archived"
            | "A built-in agent cannot be removed"
            | "A built-in agent cannot be deleted"
            | "Invalid agent status" => crate::bad(&message),
            "Only the agent owner can delete it permanently"
            | "Only the agent owner can archive it" => ApiError(StatusCode::FORBIDDEN, message),
            "Agent not found" => ApiError(StatusCode::NOT_FOUND, message),
            _ if message.ends_with("administration unavailable") => denied(),
            _ => error.into(),
        }
    })
}
// AGENT-REMOVE: the owner's Remove archives the agent; anyone else's leaves it and its members.
// Chat admits only active agents.
async fn remove_agent(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<ArchiveChange>,
) -> Api {
    // Runs to its end when the browser or a proxy gives up waiting, so no chat keeps working.
    webagent_boundary::spawn(async move {
        change(&app, &identity, &id, body.expected_revision, Change::Remove).await
    })
    .await
    .map_err(|error| ApiError::from(anyhow::Error::from(error)))?
}
async fn unarchive_agent(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<ArchiveChange>,
) -> Api {
    change(
        &app,
        &identity,
        &id,
        body.expected_revision,
        Change::Unarchive,
    )
    .await
}
// AGENT-DELETE: the owner permanently erases an archived agent, its sessions and its data.
async fn delete_agent(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<ArchiveChange>,
) -> Api {
    // Runs to its end when the browser or a proxy gives up waiting (#599).
    webagent_boundary::spawn(async move {
        change(&app, &identity, &id, body.expected_revision, Change::Delete).await
    })
    .await
    .map_err(|error| ApiError::from(anyhow::Error::from(error)))?
}

pub fn router() -> Router<App> {
    Router::new()
        .route("/agents", get(agents).post(create_agent))
        .route("/agents/{id}", axum::routing::delete(delete_agent))
        .route("/agents/{id}/remove", post(remove_agent))
        .route("/agents/{id}/unarchive", post(unarchive_agent))
        .route("/agents/{id}/identity", get(identity_get).put(identity_put))
        .route(
            "/agents/{id}/accounts",
            get(own_accounts::read).put(own_accounts::change),
        )
        .route("/agents/{id}/review-test", post(try_review))
        .route("/agents/{id}/reviews", get(reviews))
        .route("/agents/{id}/reviews/{row}", post(mark_review))
}

/// Nested under the authenticated administrator router at its existing URL.
pub fn admin_router() -> Router<App> {
    Router::new()
        .route(
            "/agents/{id}/status",
            get(agent_status).put(change_agent_status),
        )
        .route("/agents/{id}/safety-check", post(check_stopped_agent))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_selection::ModelSelectionStoreExt;
    use crate::runtime_tests::{fixture, selection_fixture};
    async fn tenant_user(app: &App, name: &str) -> String {
        let account = app
            .store
            .create_user_account(name, "long-hash-placeholder")
            .await
            .unwrap();
        let id = account["user_id"].as_str().unwrap();
        app.store
            .update_account_access(
                id,
                1,
                crate::access::AccountStatus::Active,
                app.store.full_user_tier().await,
            )
            .await
            .unwrap();
        id.to_owned()
    }
    /// #519 step 3: a stopped agent is listed apart, with its reason, for its owner and
    /// administrators only; just an administrator can have it checked again, and it returns
    /// only when it passes.
    #[tokio::test]
    async fn a_stopped_agent_is_shown_with_its_reason_and_returns_after_a_passed_check() {
        let (_root, app) = fixture().await;
        let owner = tenant_user(&app, "stop-owner").await;
        let outsider = tenant_user(&app, "stop-outsider").await;
        let agent = ensure_test_agent(&app, &owner).await.unwrap();
        let list = |user: &str| {
            let caller = json!({"_user_id":user});
            agents(
                State(app.clone()),
                Extension(caller),
                Query(RosterQuery::default()),
            )
        };
        let check = |user: &str| {
            let caller = json!({"_user_id":user});
            check_stopped_agent(State(app.clone()), Extension(caller), Path(agent.clone()))
        };
        let listed = |answer: &Value| {
            let rows = answer["agents"].as_array().unwrap();
            rows.iter().any(|row| row["id"] == agent.as_str())
        };
        let before = list(&owner).await.unwrap().0;
        assert!(listed(&before));
        assert_eq!(before["stopped"], json!([]));

        // The new name is the one shown while the agent is stopped.
        let caller = json!({"_user_id":owner});
        let known = identity_get(
            State(app.clone()),
            Extension(caller.clone()),
            Path(agent.clone()),
        )
        .await
        .unwrap()
        .0;
        let save = |known: &Value, name: &str| {
            let body = json!({"revision":known["revision"],"name":name,"description":"Boats"});
            update_identity(app.clone(), caller.clone(), agent.clone(), body)
        };
        let renamed = save(&known, "Harbour").await.unwrap().0;
        // Another name ends the old links and says so; the same name saved again ends none.
        let (old, new) = (&known["short_name"], &renamed["short_name"]);
        assert_ne!(old, new);
        assert!(new.as_str().unwrap().starts_with("harbour-"), "{new}");
        let said = renamed["links_ended"].as_str().unwrap();
        assert!(said.contains(old.as_str().unwrap()), "{said}");
        let same = save(&renamed, "Harbour").await.unwrap().0;
        assert_eq!(same["short_name"], *new);
        assert!(same.get("links_ended").is_none());

        app.store.stop_agent(&agent, "Foreign rows").await.unwrap();
        // One entry in the tracker, without the name, and none on a second call.
        for _ in 0..2 {
            report_stopped(&app.store).await.unwrap();
            let tracker = webagent_issue_reporting::Issues::open(&app.store.root)
                .await
                .unwrap();
            let table = tracker.table().await.unwrap();
            assert_eq!(table["entries"].as_array().unwrap().len(), 1);
            assert_eq!(table["entries"][0]["occurrences"], 1);
            assert!(table.to_string().contains(agent.as_str()));
            assert!(!table.to_string().contains("Harbour"));
        }
        for (user, is_owner, can_check) in [(owner.as_str(), true, false), ("admin", false, true)] {
            let answer = list(user).await.unwrap().0;
            assert!(!listed(&answer), "{answer}");
            let row = &answer["stopped"][0];
            assert_eq!(row["id"], agent.as_str());
            assert_eq!(row["reason"], "Foreign rows");
            assert_eq!(row["name"], "Harbour");
            assert!(row["stopped_at"].is_i64() || row["stopped_at"].is_u64());
            assert_eq!(row["is_owner"], is_owner);
            assert_eq!(row["can_check"], can_check);
        }
        let other = list(&outsider).await.unwrap().0;
        assert!(!listed(&other));
        assert_eq!(other["stopped"], json!([]));

        let browser = json!({"_user_id":"admin","_credential":"agent_browser"});
        let seen = agents(
            State(app.clone()),
            Extension(browser),
            Query(RosterQuery::default()),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(seen["stopped"], json!([]));

        for user in [&owner, &outsider] {
            assert_eq!(check(user).await.unwrap_err().0, StatusCode::FORBIDDEN);
        }
        // Without its database it stays stopped, and none is made.
        let database = app
            .store
            .root
            .join("agent_data")
            .join(&agent)
            .join(format!("{agent}.db"));
        let aside = database.with_extension("aside");
        std::fs::rename(&database, &aside).unwrap();
        let refused = check("admin").await.unwrap().0;
        assert_eq!(refused["open"], false);
        assert!(refused["reason"]
            .as_str()
            .is_some_and(|text| !text.is_empty()));
        assert!(!database.exists());
        std::fs::rename(&aside, &database).unwrap();
        assert_eq!(check("admin").await.unwrap().0, json!({"open":true}));
        let after = list(&owner).await.unwrap().0;
        assert!(listed(&after));
        assert_eq!(after["stopped"], json!([]));
    }
    #[tokio::test]
    async fn agent_status_api_disables_calls_and_rejects_stale_revision() {
        let (_root, app) = fixture().await;
        let admin = json!({"_user_id":"admin"});
        let Json(before) = agent_status(
            State(app.clone()),
            Extension(admin.clone()),
            Path("shared_default".into()),
        )
        .await
        .unwrap();
        let revision = before["revision"].as_u64().unwrap();
        let Json(disabled) = change_agent_status(
            State(app.clone()),
            Extension(admin.clone()),
            Path("shared_default".into()),
            Json(AgentStatusChange {
                expected_revision: revision,
                status: "disabled".into(),
            }),
        )
        .await
        .unwrap();
        assert_eq!(disabled["status"], "disabled");
        assert!(!app
            .store
            .live_access("admin", "shared_default")
            .await
            .unwrap()
            .admitted());
        assert!(change_agent_status(
            State(app.clone()),
            Extension(admin),
            Path("shared_default".into()),
            Json(AgentStatusChange {
                expected_revision: revision,
                status: "active".into()
            })
        )
        .await
        .is_err());
        let outsider = tenant_user(&app, "status-outsider").await;
        assert_eq!(
            agent_status(
                State(app),
                Extension(json!({"_user_id":outsider})),
                Path("shared_default".into())
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::FORBIDDEN
        );
    }
    /// Who can use an agent: a new one starts as Registered, both choices save, and only the open
    /// app link needs the owner's plan to have visitors without a widget.
    #[tokio::test]
    async fn who_can_use_an_agent_is_two_choices_and_the_plan_limits_only_the_link() {
        use webagent_access_host_storage::{
            AccessPolicyStore, AccessRepositoryStore, AccountsInit,
        };
        use webagent_accounts_host::AccountsStore;
        let (_root, app) = fixture().await;
        app.store.set_registration_policy("open").unwrap();
        let owner = tenant_user(&app, "choice-owner").await;
        let other = tenant_user(&app, "choice-other").await;
        let caller = json!({"_user_id":owner});
        let agent = ensure_test_agent(&app, &owner).await.unwrap();
        let read = || identity(app.clone(), caller.clone(), agent.clone());
        let save = |access: Value| {
            let (app, caller, agent) = (app.clone(), caller.clone(), agent.clone());
            async move {
                let now = identity(app.clone(), caller.clone(), agent.clone()).await?;
                let body = json!({"revision":now.0["revision"],"member_access":access});
                update_identity(app, caller, agent, body).await
            }
        };
        let guest = app.store.create_guest_account().await.unwrap();
        let guest = guest["user_id"].as_str().unwrap().to_owned();
        let level = |user: String| {
            let (app, agent) = (app.clone(), agent.clone());
            async move {
                let access = app.store.live_access(&user, &agent).await.unwrap();
                access
                    .admitted()
                    .then(|| access.capability_level.id.clone())
            }
        };
        let first = read().await.unwrap().0;
        assert_eq!(first["member_access"]["visitor_access"], false);
        assert!(first["member_access"].get("app_login_members").is_none());
        assert_eq!(first["private"], false);
        assert!(first["new_guests"].is_null());
        assert_eq!(first["visitor_messages"]["paying"], false);
        // Whether the owner pays is for the owner and the app's administrators, the number for all.
        let shown = |caller: String| {
            let (app, agent) = (app.clone(), agent.clone());
            async move { visitor_messages(&app, &caller, &agent).await }
        };
        let (own, others) = (shown(owner.clone()).await, shown(other.clone()).await);
        assert!(others.get("paying").is_none(), "{others}");
        assert_eq!(others["now"], own["now"]);
        assert_eq!(shown("admin".into()).await["paying"], false);
        assert_eq!(level(other.clone()).await.as_deref(), Some("member"));
        assert_eq!(level(guest.clone()).await, None);
        // The retired switch is refused, not silently read as something else.
        let old = json!({"visitor_access":false,"app_login_members":false});
        assert_eq!(save(old).await.unwrap_err().0, StatusCode::BAD_REQUEST);

        // A plan with widgets only: Visitors saves, the open link does not.
        let tier = app.store.account_by_id(&owner).await.unwrap().unwrap()["tier_id"].clone();
        let tier = tier.as_str().unwrap().to_owned();
        let plan = |visitors: bool| {
            let mut policy = app.store.read_access_policy().unwrap();
            policy["tiers"][&tier]["owner_limits"]["public_visitors"] = json!(visitors);
            app.store.write_access_policy(&policy).unwrap();
        };
        let visitors = json!({"visitor_access":true});
        let shared = json!({"visitor_access":true,"share_link":true});
        plan(false);
        assert!(save(visitors.clone()).await.is_ok());
        assert_eq!(
            save(shared.clone()).await.unwrap_err().0,
            StatusCode::CONFLICT
        );
        assert_eq!(level(guest.clone()).await, None);
        plan(true);
        assert_eq!(level(guest.clone()).await, None, "the link is still closed");
        assert!(save(shared).await.is_ok());
        assert_eq!(level(guest.clone()).await.as_deref(), Some("visitor"));
        assert_eq!(level(other.clone()).await.as_deref(), Some("member"));
        // The plan loses it later: the link closes without a save.
        plan(false);
        assert_eq!(level(guest.clone()).await, None);
        plan(true);
        assert!(save(json!({"visitor_access":false,"share_link":true}))
            .await
            .is_ok());
        assert_eq!(level(guest).await, None);
        assert_eq!(level(other).await.as_deref(), Some("member"));
    }
    /// The built-in Designer is private by its id: nobody joins it, and its page cannot open it.
    #[tokio::test]
    async fn the_built_in_designer_stays_private_whatever_is_saved_or_stored() {
        use crate::agent_storage::AgentStorageStoreExt;
        use webagent_access_host_storage::{AccessRepositoryStore, AccountsInit};
        use webagent_accounts_host::AccountsStore;
        let (_root, app) = fixture().await;
        app.store.set_registration_policy("open").unwrap();
        app.store.ensure_designer_agent().await.unwrap();
        let id = webagent_agents::designer::AGENT;
        let admin = json!({"_user_id":"admin"});
        let person = tenant_user(&app, "designer-person").await;
        let guest = app.store.create_guest_account().await.unwrap();
        let guest = guest["user_id"].as_str().unwrap().to_owned();
        let seen = identity(app.clone(), admin.clone(), id.into())
            .await
            .unwrap()
            .0;
        assert_eq!(seen["private"], true);
        for (access, saves) in [
            (json!({"visitor_access":true}), false),
            (json!({"share_link":true}), false),
            (json!({"conversation_privacy":"private"}), true),
        ] {
            let body = json!({"revision":seen["revision"],"member_access":access});
            let saved = update_identity(app.clone(), admin.clone(), id.into(), body).await;
            assert_eq!(saved.is_ok(), saves);
        }
        let everything = json!({"visitor_access":true,"share_link":true,"app_login_members":true});
        crate::runtime_tests::set_member_access(&app, id, everything).await;
        app.store
            .set_agent_membership(&guest, id, crate::access::Relationship::Caller, 0)
            .await
            .unwrap();
        for user in [&person, &guest] {
            assert!(!app.store.live_access(user, id).await.unwrap().admitted());
        }
        assert!(app.store.live_access("admin", id).await.unwrap().admitted());
        // Someone the owner gives a level is in, as before.
        app.store
            .set_agent_membership(&person, id, crate::access::Relationship::Member, 0)
            .await
            .unwrap();
        assert!(app.store.live_access(&person, id).await.unwrap().admitted());
    }
    /// The Build Auditor and the Broker Steward: made once, private, and kept with their names.
    #[tokio::test]
    async fn the_build_agents_stay_with_their_names_and_keep_their_own_changes() {
        use crate::agent_storage::AgentStorageStoreExt;
        let (_root, app) = fixture().await;
        let admin = json!({"_user_id":"admin"});
        for agent in &webagent_agents::build_agents::ALL {
            app.store.ensure_build_agent(agent).await.unwrap();
            let read = || {
                identity_get(
                    State(app.clone()),
                    Extension(admin.clone()),
                    Path(agent.id.into()),
                )
            };
            let Json(before) = read().await.unwrap();
            assert_eq!(before["private"], true);
            let save = |change: Value| {
                identity_put(
                    State(app.clone()),
                    Extension(admin.clone()),
                    Path(agent.id.into()),
                    Json(serde_json::from_value(change).unwrap()),
                )
            };
            let refused = save(json!({"revision":before["revision"],"name":"Other"}))
                .await
                .unwrap_err();
            assert_eq!(refused.0, StatusCode::BAD_REQUEST);
            let _ = save(
                json!({"revision":before["revision"],"name":before["name"],"description":"Mine"}),
            )
            .await
            .unwrap();
            // The next start writes over nothing.
            app.store.ensure_build_agent(agent).await.unwrap();
            let Json(after) = read().await.unwrap();
            assert_eq!(after["description"], "Mine");
            assert_eq!(after["name"], before["name"]);
            let body = || {
                Json(ArchiveChange {
                    expected_revision: after["revision"].as_u64().unwrap(),
                })
            };
            let archived = remove_agent(
                State(app.clone()),
                Extension(admin.clone()),
                Path(agent.id.into()),
                body(),
            )
            .await;
            assert_eq!(archived.unwrap_err().0, StatusCode::BAD_REQUEST);
            let deleted = delete_agent(
                State(app.clone()),
                Extension(admin.clone()),
                Path(agent.id.into()),
                body(),
            )
            .await;
            assert_eq!(deleted.unwrap_err().0, StatusCode::BAD_REQUEST);
        }
        // The next start's directory pass takes them like any other agent.
        let root = app.store.root.clone();
        app.store.migrate_agent_storage(&root).await.unwrap();
    }
    #[tokio::test]
    async fn the_built_in_designer_cannot_be_archived_restored_or_deleted() {
        use crate::agent_storage::AgentStorageStoreExt;
        let (_root, app) = fixture().await;
        app.store.ensure_designer_agent().await.unwrap();
        let admin = json!({"_user_id":"admin"});
        let id = webagent_agents::designer::AGENT;
        let body = || {
            Json(ArchiveChange {
                expected_revision: 1,
            })
        };
        for refused in [
            remove_agent(
                State(app.clone()),
                Extension(admin.clone()),
                Path(id.into()),
                body(),
            )
            .await,
            unarchive_agent(
                State(app.clone()),
                Extension(admin.clone()),
                Path(id.into()),
                body(),
            )
            .await,
            delete_agent(
                State(app.clone()),
                Extension(admin.clone()),
                Path(id.into()),
                body(),
            )
            .await,
        ] {
            assert_eq!(refused.unwrap_err().0, StatusCode::BAD_REQUEST);
        }
        let present: Option<String> =
            sqlx::query_scalar("SELECT id FROM agent_directory WHERE id=?")
                .bind(id)
                .fetch_optional(&app.store.app_pool)
                .await
                .unwrap();
        assert!(present.is_some(), "still there");
    }

    #[tokio::test]
    async fn archive_api_hides_blocks_unarchives_and_deletes_owned_agents() {
        let (_root, app) = fixture().await;
        let owner = json!({"_user_id":tenant_user(&app, "archive-owner").await});
        let Json(created) = create_agent(
            State(app.clone()),
            Extension(owner.clone()),
            Json(NewAgent {
                client_request_id: "archive-agent".into(),
                name: "Archive agent".into(),
                description: None,
            }),
        )
        .await
        .unwrap();
        let id = created["id"].as_str().unwrap().to_owned();
        let roster = |archived: bool| {
            let (app, owner) = (app.clone(), owner.clone());
            async move {
                let Json(value) = agents(
                    State(app),
                    Extension(owner),
                    Query(RosterQuery { archived }),
                )
                .await
                .unwrap();
                value["agents"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|agent| agent["id"].as_str().unwrap().to_owned())
                    .collect::<Vec<_>>()
            }
        };
        assert!(roster(false).await.contains(&id));
        assert!(!roster(true).await.contains(&id));
        let view = app.store.for_agent(&id).await.unwrap();
        let revision = status_value(&view, &id).await.unwrap()["revision"]
            .as_u64()
            .unwrap();
        assert_eq!(
            remove_agent(
                State(app.clone()),
                Extension(owner.clone()),
                Path("shared_default".into()),
                Json(ArchiveChange {
                    expected_revision: 1
                }),
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::BAD_REQUEST
        );
        // Anyone but the owner leaves: off their list and the member list, agent untouched.
        let leaver_id = tenant_user(&app, "archive-leaver").await;
        view.access_repository()
            .manage_agent_member(
                owner["_user_id"].as_str().unwrap(),
                &leaver_id,
                &id,
                Some("member"),
                false,
                0,
            )
            .await
            .unwrap();
        let leaver = json!({"_user_id":leaver_id});
        let sees = |identity: Value| {
            let (app, id) = (app.clone(), id.clone());
            async move {
                let Json(value) = agents(
                    State(app),
                    Extension(identity),
                    Query(RosterQuery::default()),
                )
                .await
                .unwrap();
                value["agents"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|agent| agent["id"] == id.as_str())
            }
        };
        assert!(sees(leaver.clone()).await);
        let Json(left) = remove_agent(
            State(app.clone()),
            Extension(leaver.clone()),
            Path(id.clone()),
            Json(ArchiveChange {
                expected_revision: revision,
            }),
        )
        .await
        .unwrap();
        assert_eq!(left["removed"], true);
        assert!(!sees(leaver).await);
        assert!(sees(owner.clone()).await, "the owner keeps the agent");
        // Access granted only by app login stays gone too.
        let outsider = json!({"_user_id":tenant_user(&app, "archive-outsider").await});
        if sees(outsider.clone()).await {
            let _ = remove_agent(
                State(app.clone()),
                Extension(outsider.clone()),
                Path(id.clone()),
                Json(ArchiveChange {
                    expected_revision: revision,
                }),
            )
            .await
            .unwrap();
            assert!(!sees(outsider).await);
        }
        // Membership writes advance the agent revision.
        let revision = status_value(&view, &id).await.unwrap()["revision"]
            .as_u64()
            .unwrap();
        assert!(app
            .store
            .agent_memberships(&id)
            .await
            .unwrap()
            .iter()
            .all(|member| member["user_id"] != leaver_id.as_str()));
        let Json(archived) = remove_agent(
            State(app.clone()),
            Extension(owner.clone()),
            Path(id.clone()),
            Json(ArchiveChange {
                expected_revision: revision,
            }),
        )
        .await
        .unwrap();
        assert_eq!(archived["status"], "archived");
        assert!(!roster(false).await.contains(&id));
        assert_eq!(roster(true).await, vec![id.clone()]);
        let owner_id = owner["_user_id"].as_str().unwrap();
        assert!(!app
            .store
            .live_access(owner_id, &id)
            .await
            .unwrap()
            .admitted());
        assert_eq!(
            unarchive_agent(
                State(app.clone()),
                Extension(owner.clone()),
                Path(id.clone()),
                Json(ArchiveChange {
                    expected_revision: revision
                }),
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::CONFLICT
        );
        let Json(unarchived) = unarchive_agent(
            State(app.clone()),
            Extension(owner.clone()),
            Path(id.clone()),
            Json(ArchiveChange {
                expected_revision: revision + 1,
            }),
        )
        .await
        .unwrap();
        assert_eq!(unarchived["status"], "active");
        assert!(roster(false).await.contains(&id));
        assert!(roster(true).await.is_empty());
        let remove = |identity: Value, expected_revision: u64| {
            let (app, id) = (app.clone(), id.clone());
            async move {
                delete_agent(
                    State(app),
                    Extension(identity),
                    Path(id),
                    Json(ArchiveChange { expected_revision }),
                )
                .await
            }
        };
        assert_eq!(
            remove(owner.clone(), revision + 2).await.unwrap_err().0,
            StatusCode::CONFLICT,
            "only an archived agent can be deleted"
        );
        let _ = remove_agent(
            State(app.clone()),
            Extension(owner.clone()),
            Path(id.clone()),
            Json(ArchiveChange {
                expected_revision: revision + 2,
            }),
        )
        .await
        .unwrap();
        let user = app.store.for_user(owner_id).await.unwrap();
        let sid = uuid::Uuid::new_v4().to_string();
        user.put(
            &format!("session:{sid}"),
            &json!({"id":sid,"agent_id":id,"status":"archived","metadata_revision":1}),
        )
        .await
        .unwrap();
        let member = json!({"_user_id":tenant_user(&app, "archive-member").await});
        assert!(remove(member, revision + 3).await.is_err());
        let Json(deleted) = remove(owner.clone(), revision + 3).await.unwrap();
        assert_eq!(deleted["deleted"], true);
        assert!(roster(true).await.is_empty());
        assert!(app.store.for_agent(&id).await.is_err());
        assert!(!app.store.root.join("agent_data").join(&id).exists());
        assert_eq!(
            user.get(&format!("session:{sid}")).await.unwrap().unwrap()["status"],
            "deleted"
        );
        assert_eq!(
            remove(owner.clone(), revision + 3).await.unwrap_err().0,
            StatusCode::FORBIDDEN,
            "a deleted agent is no longer administrable"
        );
    }
    /// #644: while a stuck tool worker keeps archiving waiting, the gate is free for every other
    /// write, and the archive ends with its runs stopped.
    #[tokio::test]
    async fn archiving_an_agent_leaves_the_gate_free_while_a_worker_is_stuck() {
        let wait = std::time::Duration::from_secs;
        let (_root, app) = fixture().await;
        let owner = json!({"_user_id":app.store.current_user_id()});
        let Json(created) = create_agent(
            State(app.clone()),
            Extension(owner.clone()),
            Json(NewAgent {
                client_request_id: "stuck-agent".into(),
                name: "Stuck agent".into(),
                description: None,
            }),
        )
        .await
        .unwrap();
        let id = created["id"].as_str().unwrap().to_owned();
        let sid = uuid::Uuid::new_v4().to_string();
        app.store
            .put(
                &format!("session:{sid}"),
                &json!({"id":sid,"agent_id":id,"status":"active","metadata_revision":1}),
            )
            .await
            .unwrap();
        // The new agent has no model, so its run is queued on the default agent and moved.
        let carrier = crate::runtime_tests::conversation(&app).await;
        let run = crate::runtime_tests::queued(&app, &carrier).await;
        crate::runtime_tests::running(&app, &run, "stuck-worker").await;
        let mut moved = app.run(&run).await.unwrap();
        moved["agent_id"] = json!(id);
        moved["session_id"] = json!(sid);
        app.save(&mut moved).await.unwrap();
        // A second chat, whose resources must stay once the agent is switched on again.
        let other = uuid::Uuid::new_v4().to_string();
        app.store
            .put(
                &format!("session:{other}"),
                &json!({"id":other,"agent_id":id,"status":"active","metadata_revision":1}),
            )
            .await
            .unwrap();
        let view = app.store.for_agent(&id).await.unwrap();
        let revision = status_value(&view, &id).await.unwrap()["revision"]
            .as_u64()
            .unwrap();
        // Takes the call and never answers it.
        let worker = tokio::net::UnixListener::bind(&app.tool_socket).unwrap();
        let archive = tokio::spawn(remove_agent(
            State(app.clone()),
            Extension(owner.clone()),
            Path(id.clone()),
            Json(ArchiveChange {
                expected_revision: revision,
            }),
        ));
        let _held = tokio::time::timeout(wait(30), worker.accept())
            .await
            .expect("the chat's resources are being closed")
            .unwrap();
        drop(
            tokio::time::timeout(wait(3), app.gate.lock())
                .await
                .expect("other writes go on"),
        );
        assert_eq!(app.run(&run).await.unwrap()["status"], "stopped");
        // Switched on again while the first chat still closes: the other chat is left alone.
        let _ = unarchive_agent(
            State(app.clone()),
            Extension(owner.clone()),
            Path(id.clone()),
            Json(ArchiveChange {
                expected_revision: revision + 1,
            }),
        )
        .await
        .unwrap();
        let Json(archived) = tokio::time::timeout(wait(60), archive)
            .await
            .expect("archiving ends")
            .unwrap()
            .unwrap();
        assert_eq!(archived["status"], "archived");
        assert!(archived["follow_up_error"].is_string(), "{archived}");
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(500), worker.accept())
                .await
                .is_err(),
            "no other chat was closed after the agent was switched on again"
        );
    }
    /// Somebody half made in a client group whose file is gone keeps nobody from deleting an agent
    /// that uses other accounts; an agent of that very group stays, with their chats.
    #[tokio::test]
    async fn an_unreadable_client_group_holds_up_only_its_own_agents_deletion() {
        use webagent_accounts_host::place;
        let (_root, app) = fixture().await;
        let store = &app.store;
        let owner = json!({"_user_id":store.current_user_id()});
        let group = place::make_group(&store.root, &store.app_pool, &store.codec, "admin")
            .await
            .unwrap();
        let folder = store.root.join("user_accounts").join(group.as_str());
        std::fs::rename(&folder, store.root.join("aside")).unwrap();
        sqlx::query("INSERT INTO account_index(user_id,accounts_id,pending) VALUES('half',?,1)")
            .bind(group.as_str())
            .execute(&store.app_pool)
            .await
            .unwrap();
        for (name, in_group) in [("elsewhere", false), ("of-the-group", true)] {
            let Json(created) = create_agent(
                State(app.clone()),
                Extension(owner.clone()),
                Json(NewAgent {
                    client_request_id: name.into(),
                    name: name.into(),
                    description: None,
                }),
            )
            .await
            .unwrap();
            let id = created["id"].as_str().unwrap().to_owned();
            let view = store.for_agent(&id).await.unwrap();
            let revision = status_value(&view, &id).await.unwrap()["revision"]
                .as_u64()
                .unwrap();
            let _ = remove_agent(
                State(app.clone()),
                Extension(owner.clone()),
                Path(id.clone()),
                Json(ArchiveChange {
                    expected_revision: revision,
                }),
            )
            .await
            .unwrap();
            if in_group {
                sqlx::query("UPDATE agents SET accounts_id=?")
                    .bind(group.as_str())
                    .execute(&view.agent_pool)
                    .await
                    .unwrap();
            }
            let deleted = delete_agent(
                State(app.clone()),
                Extension(owner.clone()),
                Path(id.clone()),
                Json(ArchiveChange {
                    expected_revision: revision + 1,
                }),
            )
            .await;
            assert_eq!(deleted.is_err(), in_group, "{name}");
            assert_eq!(store.root.join("agent_data").join(&id).exists(), in_group);
        }
    }
    /// #599: work still running in a chat of the agent (here a sub-agent run of another agent)
    /// is stopped, which takes the gate; and the deletion ends although its request is dropped.
    #[tokio::test]
    async fn deleting_an_agent_stops_its_work_and_outlives_its_request() {
        let (_root, app) = fixture().await;
        let owner = json!({"_user_id":app.store.current_user_id()});
        let Json(created) = create_agent(
            State(app.clone()),
            Extension(owner.clone()),
            Json(NewAgent {
                client_request_id: "outlive-agent".into(),
                name: "Outlive agent".into(),
                description: None,
            }),
        )
        .await
        .unwrap();
        let id = created["id"].as_str().unwrap().to_owned();
        let child = crate::runtime_tests::conversation(&app).await;
        let run = crate::runtime_tests::queued(&app, &child).await;
        let sid = uuid::Uuid::new_v4().to_string();
        app.store
            .put(
                &format!("session:{sid}"),
                &json!({"id":sid,"agent_id":id,"status":"archived","metadata_revision":1}),
            )
            .await
            .unwrap();
        app.store
            .put(
                &format!("receipt:agent_message:{sid}:child"),
                &json!({"result":{"session_created":true,"session_id":child}}),
            )
            .await
            .unwrap();
        let view = app.store.for_agent(&id).await.unwrap();
        let revision = status_value(&view, &id).await.unwrap()["revision"]
            .as_u64()
            .unwrap();
        let _ = remove_agent(
            State(app.clone()),
            Extension(owner.clone()),
            Path(id.clone()),
            Json(ArchiveChange {
                expected_revision: revision,
            }),
        )
        .await
        .unwrap();
        assert_eq!(app.run(&run).await.unwrap()["status"], "queued");
        let request = delete_agent(
            State(app.clone()),
            Extension(owner),
            Path(id.clone()),
            Json(ArchiveChange {
                expected_revision: revision + 1,
            }),
        );
        let _ = tokio::time::timeout(std::time::Duration::from_millis(1), request).await;
        let folder = app.store.root.join("agent_data").join(&id);
        for _ in 0..200 {
            if !folder.exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        assert!(!folder.exists(), "the deletion ran to its end");
        assert_eq!(app.run(&run).await.unwrap()["status"], "cancelled");
        assert_eq!(
            app.store
                .get(&format!("session:{sid}"))
                .await
                .unwrap()
                .unwrap()["status"],
            "deleted"
        );
    }
    #[tokio::test]
    async fn visibility_preferences_save_mode_with_revision_fence() {
        let (_root, app) = fixture().await;
        let identity = json!({"_user_id":"admin"});
        let Json(before) = identity_get(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
        )
        .await
        .unwrap();
        assert_eq!(before["message_visibility"]["mode"], "manual");
        let patch = |revision, guidance: &str| IdentityUpdate {
            member_access: None,
            tool_result_deduplication: None,
            secret_guard: None,
            shared_chat: None,
            revision,
            name: None,
            description: None,
            avatar_color: None,
            avatar_image: None,
            admin_contact_email: None,
            execution_modes: None,
            default_execution_mode: None,
            message_visibility: Some(crate::gate_controls::AgentVisibility {
                mode: crate::gate_controls::PromotionMode::Auto,
                guidance: guidance.into(),
            }),
            closing_message: None,
            voice_output: None,
            manager_incoming_message: None,
            compaction_thresholds: None,
            tool_output_policy: None,
            reset_tool_output_policy: None,
            reset_compaction_thresholds: None,
        };
        let revision = before["revision"].as_i64().unwrap();
        let Json(saved) = identity_put(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
            Json(patch(revision, "Keep progress concise")),
        )
        .await
        .unwrap();
        assert_eq!(saved["message_visibility"]["mode"], "auto");
        assert!(saved["message_visibility"].get("format").is_none());
        let settings = crate::gate_controls::agent_visibility((&app.store), "shared_default")
            .await
            .unwrap();
        assert_eq!(settings.mode, crate::gate_controls::PromotionMode::Auto);
        assert_eq!(settings.guidance, "Keep progress concise");
        let Json(reloaded) = identity_get(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
        )
        .await
        .unwrap();
        assert_eq!(reloaded, saved);
        assert_eq!(
            identity_put(
                State(app.clone()),
                Extension(identity.clone()),
                Path("shared_default".into()),
                Json(patch(revision, "stale"))
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::CONFLICT
        );
        let outsider = tenant_user(&app, "visibility-outsider").await;
        assert!(identity_put(
            State(app.clone()),
            Extension(json!({"_user_id":outsider})),
            Path("shared_default".into()),
            Json(patch(revision + 1, "forbidden"))
        )
        .await
        .is_err());
        assert!(identity_put(
            State(app.clone()),
            Extension(identity),
            Path("shared_default".into()),
            Json(patch(revision + 1, &"x".repeat(4097)))
        )
        .await
        .is_err());
    }
    /// Agent toggle and tool inclusion remain independent, including legacy shared-key metadata.
    #[tokio::test]
    async fn dedup_policy_and_tool_overrides_are_independent_and_migrate_atomically() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let id = "shared_default".to_owned();
        let identity = json!({"_user_id":app.store.current_user_id()});
        let blob: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
            .bind(&id)
            .fetch_one(&app.store.agent_pool)
            .await
            .unwrap();
        let mut metadata = app.store.unseal(&blob).unwrap();
        metadata["tool_result_deduplication"] = json!({"enabled":false,"file_read":false});
        metadata
            .as_object_mut()
            .unwrap()
            .remove("tool_result_deduplication_tools");
        sqlx::query("UPDATE agents SET metadata=? WHERE id=?")
            .bind(app.store.seal_agent(&metadata).unwrap())
            .bind(&id)
            .execute(&app.store.agent_pool)
            .await
            .unwrap();
        let legacy = identity_get(
            State(app.clone()),
            Extension(identity.clone()),
            Path(id.clone()),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(
            legacy["tool_result_deduplication"],
            json!({"enabled":false})
        );
        let before = app.store.agent_abilities().await.unwrap();
        assert_eq!(
            before["tool_result_deduplication"],
            json!({"file_read":false})
        );
        let update = |revision: i64, enabled: bool| {
            serde_json::from_value::<IdentityUpdate>(json!({
            "revision":revision,"tool_result_deduplication":{"enabled":enabled}}))
            .unwrap()
        };
        let saved = identity_put(
            State(app.clone()),
            Extension(identity.clone()),
            Path(id.clone()),
            Json(update(legacy["revision"].as_i64().unwrap(), true)),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(saved["tool_result_deduplication"], json!({"enabled":true}));
        let controls = app.store.agent_abilities().await.unwrap();
        assert_eq!(controls["tool_result_deduplication"]["file_read"], false);
        // Exercise the actual authenticated ability route without exposing its private module.
        use tower::ServiceExt;
        let token = crate::runtime_tests::new_cookie();
        app.store.put_account_doc(&format!("auth:{}",crate::digest(&json!(token))),
            &json!({"csrf":"fixture","expires":crate::now()+3600,"generation":"fixture-generation"})).await.unwrap();
        let request = axum::http::Request::builder()
            .method("PUT")
            .uri(format!(
                "/api/v3/agents/{id}/abilities/codebase_admin/tools/file_read/result-deduplication"
            ))
            .header("content-type", "application/json")
            .header("cookie", format!("v3_session={token}"))
            .header("x-csrf-token", "fixture")
            .body(axum::body::Body::from(
                json!({"expected_revision":controls["revision"],"included":true}).to_string(),
            ))
            .unwrap();
        assert_eq!(
            crate::api::router(app.clone())
                .oneshot(request)
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        let after_tool = identity_get(
            State(app.clone()),
            Extension(identity.clone()),
            Path(id.clone()),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(
            after_tool["tool_result_deduplication"],
            json!({"enabled":true})
        );
        assert_eq!(
            identity_put(
                State(app.clone()),
                Extension(identity.clone()),
                Path(id.clone()),
                Json(update(saved["revision"].as_i64().unwrap(), false))
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::CONFLICT
        );
        let _ = identity_put(
            State(app.clone()),
            Extension(identity.clone()),
            Path(id.clone()),
            Json(update(after_tool["revision"].as_i64().unwrap(), false)),
        )
        .await
        .unwrap();
        let final_policy = crate::tool_output::dedup_policy((&app.store), &id)
            .await
            .unwrap();
        assert!(!final_policy.enabled);
        let final_tools = app.store.agent_abilities().await.unwrap();
        assert_eq!(final_tools["tool_result_deduplication"]["file_read"], true);
        for key in ["visibility", "tool_modes", "tool_execution"] {
            assert_eq!(final_tools[key], before[key]);
        }
        let blob: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
            .bind(&id)
            .fetch_one(&app.store.agent_pool)
            .await
            .unwrap();
        let migrated = app.store.unseal(&blob).unwrap();
        assert_eq!(
            migrated["tool_result_deduplication"],
            json!({"enabled":false})
        );
        assert_eq!(
            migrated["tool_result_deduplication_tools"],
            json!({"file_read":true})
        );
        assert!(
            serde_json::from_value::<IdentityUpdate>(json!({"revision":1,
            "tool_result_deduplication":{"enabled":true,"file_read":false}}))
            .is_err()
        );
    }

    #[tokio::test]
    async fn identity_compaction_thresholds_are_agent_scoped_and_validated() {
        let (_root, app) = fixture().await;
        let identity = json!({"_user_id":"admin"});
        let Json(before) = identity_get(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
        )
        .await
        .unwrap();
        assert_eq!(before["compaction_overridden"], false);
        let defaults = &before["compaction_defaults"];
        let tail = defaults["tail_floor_tokens"].as_u64().unwrap() as usize + 1000;
        let update = |revision, tail| IdentityUpdate {
            member_access: None,
            tool_result_deduplication: None,
            secret_guard: None,
            shared_chat: None,
            revision,
            name: None,
            description: None,
            avatar_color: None,
            avatar_image: None,
            admin_contact_email: None,
            execution_modes: None,
            default_execution_mode: None,
            message_visibility: None,
            closing_message: None,
            voice_output: None,
            manager_incoming_message: None,
            compaction_thresholds: Some(crate::context_compaction::AgentThresholds {
                tail_floor_tokens: Some(tail),
                ceiling_tokens: Some(400_000),
                output_tokens: Some(32_000),
                ..crate::context_compaction::AgentThresholds::from_defaults(
                    &crate::context_compaction::Config::read(&app.compaction_config_path).unwrap(),
                )
            }),
            tool_output_policy: None,
            reset_tool_output_policy: None,
            reset_compaction_thresholds: None,
        };
        let revision = before["revision"].as_i64().unwrap();
        let Json(saved) = identity_put(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
            Json(update(revision, tail)),
        )
        .await
        .unwrap();
        assert_eq!(saved["compaction_overridden"], true);
        assert_eq!(
            saved["compaction_thresholds"]["tail_floor_tokens"].as_u64(),
            Some(tail as u64)
        );
        // A saved view sent back whole keeps the agent's ceiling and output reservation.
        let view: crate::context_compaction::AgentThresholds =
            serde_json::from_value(saved["compaction_thresholds"].clone()).unwrap();
        assert_eq!(
            (view.ceiling_tokens, view.output_tokens),
            (Some(400_000), Some(32_000))
        );
        // Per-model values are each model's Model page row, not Identity's.
        assert!(saved["compaction_thresholds"]["trigger_tokens"].is_null());
        let store = app.store.for_agent("shared_default").await.unwrap();
        let override_settings =
            crate::context_compaction::agent_thresholds((&store), "shared_default")
                .await
                .unwrap()
                .unwrap();
        assert_eq!(override_settings.tail_floor_tokens, Some(tail));
        assert_eq!(
            identity_put(
                State(app.clone()),
                Extension(identity.clone()),
                Path("shared_default".into()),
                Json(update(revision, tail))
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::CONFLICT
        );
        // An empty verbatim tail is refused.
        assert_eq!(
            identity_put(
                State(app.clone()),
                Extension(identity.clone()),
                Path("shared_default".into()),
                Json(update(saved["revision"].as_i64().unwrap(), 0))
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::BAD_REQUEST
        );
        // "Use app defaults" drops the override.
        let mut reset = update(saved["revision"].as_i64().unwrap(), tail);
        reset.compaction_thresholds = None;
        reset.reset_compaction_thresholds = Some(true);
        let Json(restored) = identity_put(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
            Json(reset),
        )
        .await
        .unwrap();
        assert_eq!(restored["compaction_overridden"], false);
        assert!(
            crate::context_compaction::agent_thresholds((&store), "shared_default")
                .await
                .unwrap()
                .is_none()
        );
        let outsider = tenant_user(&app, "compaction-outsider").await;
        assert_eq!(
            identity_put(
                State(app.clone()),
                Extension(json!({"_user_id":outsider})),
                Path("shared_default".into()),
                Json(update(saved["revision"].as_i64().unwrap(), tail + 1000))
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::FORBIDDEN
        );
    }
    #[tokio::test]
    async fn duplicate_result_identity_toggle_is_revision_fenced_and_manager_only() {
        let (_root, app) = fixture().await;
        let identity = json!({"_user_id":"admin"});
        let Json(before) = identity_get(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
        )
        .await
        .unwrap();
        assert_eq!(before["tool_result_deduplication"]["enabled"], true);
        let update = |revision| IdentityUpdate {
            member_access: None,
            tool_result_deduplication: Some(crate::tool_output::DedupPolicy { enabled: false }),
            secret_guard: None,
            shared_chat: None,
            revision,
            name: None,
            description: None,
            avatar_color: None,
            avatar_image: None,
            admin_contact_email: None,
            execution_modes: None,
            default_execution_mode: None,
            message_visibility: None,
            closing_message: None,
            voice_output: None,
            compaction_thresholds: None,
            manager_incoming_message: None,
            tool_output_policy: None,
            reset_tool_output_policy: None,
            reset_compaction_thresholds: None,
        };
        let revision = before["revision"].as_i64().unwrap();
        let Json(saved) = identity_put(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
            Json(update(revision)),
        )
        .await
        .unwrap();
        assert_eq!(saved["tool_result_deduplication"]["enabled"], false);
        assert_eq!(
            identity_put(
                State(app.clone()),
                Extension(identity.clone()),
                Path("shared_default".into()),
                Json(update(revision))
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::CONFLICT
        );
        let outsider = tenant_user(&app, "duplicate-result-outsider").await;
        assert_eq!(
            identity_put(
                State(app.clone()),
                Extension(json!({"_user_id":outsider})),
                Path("shared_default".into()),
                Json(update(saved["revision"].as_i64().unwrap()))
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::FORBIDDEN
        );
    }
    #[tokio::test]
    async fn tool_output_policy_roundtrips_validates_and_resets_with_identity_revision() {
        let (_root, app) = fixture().await;
        let identity = json!({"_user_id":"admin"});
        let Json(before) = identity_get(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
        )
        .await
        .unwrap();
        let defaults = crate::tool_output::Policy::live().unwrap();
        assert_eq!(before["tool_output_overridden"], false);
        assert_eq!(before["tool_output_defaults"], json!(defaults));
        assert_eq!(before["tool_output_policy"], json!(defaults));
        let edited = crate::tool_output::Policy {
            enabled: false,
            scope: crate::tool_output::Scope::Selected,
            tools: vec!["file_read".into()],
            lifetime_calls: 9,
            ordinary_chars: 32_000,
            promoted_chars: 18_000,
            refresh_on_recall: false,
            promote_on_edit: false,
        };
        let update = |revision, tool_output_policy, reset_tool_output_policy| IdentityUpdate {
            member_access: None,
            tool_result_deduplication: None,
            secret_guard: None,
            shared_chat: None,
            revision,
            name: None,
            description: None,
            avatar_color: None,
            avatar_image: None,
            admin_contact_email: None,
            execution_modes: None,
            default_execution_mode: None,
            message_visibility: None,
            closing_message: None,
            voice_output: None,
            compaction_thresholds: None,
            manager_incoming_message: None,
            tool_output_policy,
            reset_tool_output_policy,
            reset_compaction_thresholds: None,
        };
        let revision = before["revision"].as_i64().unwrap();
        let Json(saved) = identity_put(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
            Json(update(revision, Some(edited.clone()), None)),
        )
        .await
        .unwrap();
        assert_eq!(saved["tool_output_overridden"], true);
        assert_eq!(saved["tool_output_policy"], json!(edited));
        let Json(reloaded) = identity_get(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
        )
        .await
        .unwrap();
        assert_eq!(reloaded, saved);
        assert_eq!(
            identity_put(
                State(app.clone()),
                Extension(identity.clone()),
                Path("shared_default".into()),
                Json(update(revision, Some(edited.clone()), None))
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::CONFLICT
        );

        let mut invalid = edited.clone();
        invalid.lifetime_calls = 0;
        assert_eq!(
            identity_put(
                State(app.clone()),
                Extension(identity.clone()),
                Path("shared_default".into()),
                Json(update(
                    saved["revision"].as_i64().unwrap(),
                    Some(invalid),
                    None
                ))
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::BAD_REQUEST
        );
        let mut invalid = edited.clone();
        invalid.tools = vec!["file_write".into()];
        assert_eq!(
            identity_put(
                State(app.clone()),
                Extension(identity.clone()),
                Path("shared_default".into()),
                Json(update(
                    saved["revision"].as_i64().unwrap(),
                    Some(invalid),
                    None
                ))
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            identity_put(
                State(app.clone()),
                Extension(identity.clone()),
                Path("shared_default".into()),
                Json(update(
                    saved["revision"].as_i64().unwrap(),
                    Some(edited.clone()),
                    Some(true)
                ))
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::BAD_REQUEST
        );

        let outsider = tenant_user(&app, "tool-output-outsider").await;
        assert_eq!(
            identity_put(
                State(app.clone()),
                Extension(json!({"_user_id":outsider})),
                Path("shared_default".into()),
                Json(update(
                    saved["revision"].as_i64().unwrap(),
                    Some(edited.clone()),
                    None
                ))
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::FORBIDDEN
        );

        let Json(reset) = identity_put(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
            Json(update(
                saved["revision"].as_i64().unwrap(),
                None,
                Some(true),
            )),
        )
        .await
        .unwrap();
        assert_eq!(reset["tool_output_overridden"], false);
        assert_eq!(reset["tool_output_policy"], json!(defaults));
        let Json(reloaded) = identity_get(
            State(app.clone()),
            Extension(identity),
            Path("shared_default".into()),
        )
        .await
        .unwrap();
        assert_eq!(reloaded, reset);
        let store = app.store.for_agent("shared_default").await.unwrap();
        assert_eq!(
            crate::tool_output::effective((&store), "shared_default")
                .await
                .unwrap(),
            defaults
        );
    }

    #[tokio::test]
    async fn voice_output_roundtrips_and_rejects_unlisted_voices() {
        let (_root, app) = fixture().await;
        let identity = json!({"_user_id":"admin"});
        let get = || {
            identity_get(
                State(app.clone()),
                Extension(identity.clone()),
                Path("shared_default".into()),
            )
        };
        let Json(before) = get().await.unwrap();
        assert_eq!(
            before["voice_output"],
            json!({"enabled":false,"voice":"af_heart"})
        );
        assert!(before["voice_catalog"].as_array().unwrap().len() >= 28);
        let put = |body: Value| {
            identity_put(
                State(app.clone()),
                Extension(identity.clone()),
                Path("shared_default".into()),
                Json(serde_json::from_value::<IdentityUpdate>(body).unwrap()),
            )
        };
        let revision = before["revision"].clone();
        let rejected = put(json!({"revision":revision,
            "voice_output":{"enabled":true,"voice":"zf_xiaobei"}}))
        .await;
        assert_eq!(rejected.err().unwrap().0, StatusCode::BAD_REQUEST);
        let Json(saved) = put(json!({"revision":revision,
            "voice_output":{"enabled":true,"voice":"bm_george"}}))
        .await
        .unwrap();
        assert_eq!(
            saved["voice_output"],
            json!({"enabled":true,"voice":"bm_george"})
        );
        let Json(reloaded) = get().await.unwrap();
        assert_eq!(reloaded["voice_output"], saved["voice_output"]);
        let output = voice_output(&app.store, "shared_default").await.unwrap();
        assert!(output.enabled);
        assert_eq!(output.voice, "bm_george");
    }

    #[tokio::test]
    async fn notification_guidance_roundtrips_with_identity_revision() {
        let (_root, app) = fixture().await;
        let identity = json!({"_user_id":"admin"});
        let Json(before) = identity_get(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
        )
        .await
        .unwrap();
        assert_eq!(before["closing_message"]["notification_guidance"], "");
        let revision = before["revision"].as_i64().unwrap();
        let update = |revision, guidance: &str| IdentityUpdate {
            member_access: None,
            tool_result_deduplication: None,
            secret_guard: None,
            shared_chat: None,
            revision,
            name: None,
            description: None,
            avatar_color: None,
            avatar_image: None,
            admin_contact_email: None,
            execution_modes: None,
            default_execution_mode: None,
            message_visibility: None,
            closing_message: Some(crate::gate_controls::AgentClosing {
                require_flag: false,
                notification_guidance: guidance.into(),
                ..Default::default()
            }),
            voice_output: None,
            manager_incoming_message: None,
            compaction_thresholds: None,
            tool_output_policy: None,
            reset_tool_output_policy: None,
            reset_compaction_thresholds: None,
        };
        let Json(saved) = identity_put(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
            Json(update(revision, "Name the next step")),
        )
        .await
        .unwrap();
        assert_eq!(
            saved["closing_message"]["notification_guidance"],
            "Name the next step"
        );
        assert_eq!(saved["closing_message"]["require_flag"], false);
        assert_eq!(saved["closing_message"]["enabled"], true);
        let Json(reloaded) = identity_get(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
        )
        .await
        .unwrap();
        assert_eq!(reloaded, saved);
        assert_eq!(
            identity_put(
                State(app.clone()),
                Extension(identity.clone()),
                Path("shared_default".into()),
                Json(update(revision, "stale"))
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::CONFLICT
        );
        assert!(identity_put(
            State(app.clone()),
            Extension(identity),
            Path("shared_default".into()),
            Json(update(
                saved["revision"].as_i64().unwrap(),
                &"x".repeat(4097)
            ))
        )
        .await
        .is_err());
    }
    #[tokio::test]
    async fn identity_modes_persist_default_and_enforce_live_boundary() {
        let (_root, app) = fixture().await;
        let identity = json!({"_user_id":"admin"});
        let Json(before) = identity_get(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
        )
        .await
        .unwrap();
        let Json(saved) = identity_put(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
            Json(IdentityUpdate {
                member_access: None,
                tool_result_deduplication: None,
                secret_guard: None,
                shared_chat: None,
                revision: before["revision"].as_i64().unwrap(),
                name: None,
                description: None,
                avatar_color: None,
                avatar_image: None,
                admin_contact_email: None,
                execution_modes: Some(
                    json!([{"id":"review","label":"Review","prompt":"Inspect only"}]),
                ),
                default_execution_mode: Some("review".into()),
                message_visibility: None,
                closing_message: None,
                voice_output: None,
                manager_incoming_message: None,
                compaction_thresholds: None,
                tool_output_policy: None,
                reset_tool_output_policy: None,
                reset_compaction_thresholds: None,
            }),
        )
        .await
        .unwrap();
        let Json(reloaded) = identity_get(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
        )
        .await
        .unwrap();
        assert_eq!(saved, reloaded);
        let Json(session) = crate::api::create_session(
            State(app.clone()),
            Json(json!({"client_request_id":crate::uuid()})),
        )
        .await
        .unwrap();
        let sid = session["id"].as_str().unwrap();
        let mode = crate::session_mode(&app, sid).await.unwrap();
        assert_eq!(mode["execution_mode"], "review");
        assert!(mode.get("mode").is_none());
        assert_eq!(mode["definition"]["prompt"], "Inspect only");
        let mut modes = saved["execution_modes"].clone();
        modes.as_array_mut().unwrap().last_mut().unwrap()["prompt"] = json!("Inspect again");
        let _ = identity_put(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
            Json(IdentityUpdate {
                member_access: None,
                tool_result_deduplication: None,
                secret_guard: None,
                shared_chat: None,
                revision: saved["revision"].as_i64().unwrap(),
                name: None,
                description: None,
                avatar_color: None,
                avatar_image: None,
                admin_contact_email: None,
                execution_modes: Some(modes),
                default_execution_mode: None,
                message_visibility: None,
                closing_message: None,
                voice_output: None,
                manager_incoming_message: None,
                compaction_thresholds: None,
                tool_output_policy: None,
                reset_tool_output_policy: None,
                reset_compaction_thresholds: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(
            crate::session_mode(&app, sid).await.unwrap()["definition"]["prompt"],
            "Inspect again"
        );
        let Json(next) = crate::api::change_session_mode(&app, sid, "review", Some(0), None)
            .await
            .unwrap();
        assert_eq!(next["execution_mode"], "review");
        assert!(
            crate::api::change_session_mode(&app, sid, "unknown", None, None)
                .await
                .is_err()
        );
    }
    #[tokio::test]
    async fn identity_is_scoped_validated_and_revision_fenced() {
        let (_root, app) = fixture().await;
        let identity = json!({"_user_id":"admin"});
        let Json(before) = identity_get(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
        )
        .await
        .unwrap();
        let revision = before["revision"].as_i64().unwrap();
        let picture = format!("/chat-images/shared_default/{}.svg", "a".repeat(32));
        let Json(saved) = identity_put(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
            Json(IdentityUpdate {
                member_access: None,
                tool_result_deduplication: None,
                secret_guard: None,
                shared_chat: None,
                revision,
                name: Some("  Renamed  ".into()),
                description: Some("Description".into()),
                avatar_color: Some("#1d4ed8".into()),
                avatar_image: Some(picture.clone()),
                admin_contact_email: Some(" admin@example.com ".into()),
                execution_modes: None,
                default_execution_mode: None,
                message_visibility: None,
                closing_message: None,
                voice_output: None,
                manager_incoming_message: None,
                compaction_thresholds: None,
                tool_output_policy: None,
                reset_tool_output_policy: None,
                reset_compaction_thresholds: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(saved["name"], "Renamed");
        assert_eq!(saved["description"], "Description");
        assert_eq!(saved["avatar_color"], "#1D4ED8");
        assert_eq!(saved["avatar_image"], picture);
        for link in ["https://example.test/a.png", "/chat-images/other/x.svg"] {
            assert!(!avatar_link_ok("shared_default", link), "{link}");
        }
        assert!(!avatar_link_ok("another", &picture) && avatar_link_ok("another", ""));
        assert_eq!(saved["admin_contact_email"], "admin@example.com");
        assert!(identity_put(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
            Json(IdentityUpdate {
                member_access: None,
                tool_result_deduplication: None,
                secret_guard: None,
                shared_chat: None,
                revision,
                name: Some("Stale".into()),
                description: None,
                avatar_color: None,
                avatar_image: None,
                admin_contact_email: None,
                execution_modes: None,
                default_execution_mode: None,
                message_visibility: None,
                closing_message: None,
                voice_output: None,
                manager_incoming_message: None,
                compaction_thresholds: None,
                tool_output_policy: None,
                reset_tool_output_policy: None,
                reset_compaction_thresholds: None
            })
        )
        .await
        .is_err());
        assert!(identity_put(
            State(app.clone()),
            Extension(identity),
            Path("shared_default".into()),
            Json(IdentityUpdate {
                member_access: None,
                tool_result_deduplication: None,
                secret_guard: None,
                shared_chat: None,
                revision: revision + 1,
                name: Some(" ".into()),
                description: None,
                avatar_color: None,
                avatar_image: None,
                admin_contact_email: None,
                execution_modes: None,
                default_execution_mode: None,
                message_visibility: None,
                closing_message: None,
                voice_output: None,
                manager_incoming_message: None,
                compaction_thresholds: None,
                tool_output_policy: None,
                reset_tool_output_policy: None,
                reset_compaction_thresholds: None
            })
        )
        .await
        .is_err());
        let outsider = tenant_user(&app, "identity-outsider").await;
        assert!(identity_put(
            State(app.clone()),
            Extension(json!({"_user_id":outsider})),
            Path("shared_default".into()),
            Json(IdentityUpdate {
                member_access: None,
                tool_result_deduplication: None,
                secret_guard: None,
                shared_chat: None,
                revision: revision + 1,
                name: Some("Forbidden".into()),
                description: None,
                avatar_color: None,
                avatar_image: None,
                admin_contact_email: None,
                execution_modes: None,
                default_execution_mode: None,
                message_visibility: None,
                closing_message: None,
                voice_output: None,
                manager_incoming_message: None,
                compaction_thresholds: None,
                tool_output_policy: None,
                reset_tool_output_policy: None,
                reset_compaction_thresholds: None
            })
        )
        .await
        .is_err());
    }
    #[tokio::test]
    async fn identity_rejects_an_invalid_avatar_colour() {
        let (_root, app) = fixture().await;
        let identity = json!({"_user_id":"admin"});
        let Json(before) = identity_get(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
        )
        .await
        .unwrap();
        let revision = before["revision"].as_i64().unwrap();
        let failed = identity_put(
            State(app.clone()),
            Extension(identity),
            Path("shared_default".into()),
            Json(IdentityUpdate {
                member_access: None,
                tool_result_deduplication: None,
                secret_guard: None,
                shared_chat: None,
                revision,
                name: None,
                description: None,
                avatar_color: Some("#GGGGGG".into()),
                avatar_image: None,
                admin_contact_email: None,
                execution_modes: None,
                default_execution_mode: None,
                message_visibility: None,
                closing_message: None,
                voice_output: None,
                manager_incoming_message: None,
                compaction_thresholds: None,
                tool_output_policy: None,
                reset_tool_output_policy: None,
                reset_compaction_thresholds: None,
            }),
        )
        .await;
        assert_eq!(failed.unwrap_err().0, StatusCode::BAD_REQUEST);
    }
    /// An owner deletes its archived agent that has a catalog model and its own model: the
    /// agent's roster and grants leave the catalog in one new revision and nothing of other
    /// agents changes. A member, a visitor, the owner's agent browser and a widget cannot.
    #[tokio::test]
    async fn an_owner_deletes_its_agent_with_models_and_no_one_else_can() {
        use crate::model_selection::{AgentModels, Connection, ModelEntry, ModelRole, Transport};
        use std::collections::{BTreeMap, BTreeSet};
        use tower::ServiceExt;
        let (_root, app) = fixture().await;
        selection_fixture(&app).await;
        let owner_id = tenant_user(&app, "delete-owner").await;
        let owner = json!({"_user_id":owner_id});
        let Json(created) = create_agent(
            State(app.clone()),
            Extension(owner.clone()),
            Json(NewAgent {
                client_request_id: "delete-agent".into(),
                name: "Delete agent".into(),
                description: None,
            }),
        )
        .await
        .unwrap();
        let id = created["id"].as_str().unwrap().to_owned();
        // The owner's own model, in the owner's partition; other owners' models stay apart.
        let admin_before = app.store.model_catalog_of("admin").await.unwrap();
        let mut catalog = app.store.model_catalog_of(&owner_id).await.unwrap();
        catalog.connections.insert(
            "own".into(),
            Connection {
                id: "own".into(),
                owner_id: owner_id.clone(),
                transport: Transport::OpenaiSubscription,
                credential_ref: "credential:own".into(),
                allowed_agents: BTreeSet::from([id.clone()]),
                revision: 1,
                revoked: false,
            },
        );
        catalog.entries.insert(
            "own".into(),
            ModelEntry {
                id: "own".into(),
                owner_id: owner_id.clone(),
                connection_id: "own".into(),
                upstream_model: "own-model".into(),
                display_name: "own-model".into(),
                capabilities: BTreeSet::from(["text".into()]),
                allowed_agents: BTreeSet::from([id.clone()]),
                bridge_clients: Vec::new(),
                bridge_route: None,
                auto_resume_on_usage_reset: false,
                revision: 1,
            },
        );
        catalog.agent_models.insert(
            id.clone(),
            AgentModels {
                retired_limits: Default::default(),
                efforts: BTreeMap::new(),
                agent_id: id.clone(),
                owner_id: owner_id.clone(),
                entry_ids: vec!["own".into()],
                revision: 1,
                roles: BTreeMap::from([(
                    ModelRole::Standard,
                    crate::model_selection::RoleAssignment::new("own"),
                )]),
                mode_models: Default::default(),
                aliases: BTreeMap::new(),
                compaction: BTreeMap::new(),
            },
        );
        let revision = catalog.revision;
        let before = app
            .store
            .save_model_catalog(&catalog, revision)
            .await
            .unwrap();
        // Archive it first, as deleting requires.
        let view = app.store.for_agent(&id).await.unwrap();
        let status = |view: &crate::Store| {
            let (view, id) = (view.clone(), id.clone());
            async move {
                status_value(&view, &id).await.unwrap()["revision"]
                    .as_u64()
                    .unwrap()
            }
        };
        let _ = remove_agent(
            State(app.clone()),
            Extension(owner.clone()),
            Path(id.clone()),
            Json(ArchiveChange {
                expected_revision: status(&view).await,
            }),
        )
        .await
        .unwrap();
        let expected_revision = status(&view).await;
        let delete = |identity: Value| {
            let (app, id) = (app.clone(), id.clone());
            async move {
                delete_agent(
                    State(app),
                    Extension(identity),
                    Path(id),
                    Json(ArchiveChange { expected_revision }),
                )
                .await
            }
        };

        // Refused: a member, a visitor (caller), the owner's agent browser and a widget.
        let member = tenant_user(&app, "delete-member").await;
        let visitor = tenant_user(&app, "delete-visitor").await;
        for (user, relationship) in [
            (&member, crate::access::Relationship::Member),
            (&visitor, crate::access::Relationship::Caller),
        ] {
            app.store
                .set_agent_membership(user, &id, relationship, 0)
                .await
                .unwrap();
            assert_eq!(
                delete(json!({"_user_id":user})).await.unwrap_err().0,
                StatusCode::FORBIDDEN
            );
        }
        let generation = app.store.account_by_id(&owner_id).await.unwrap().unwrap()["generation"]
            .as_str()
            .unwrap()
            .to_owned();
        let browser = app
            .store
            .accounts_repository()
            .issue_trusted_browser_session(
                &owner_id,
                &generation,
                crate::now(),
                "Browser Control signed-in browser",
                600,
                webagent_accounts::AgentBrowserBinding {
                    agent_id: &id,
                    allowed_session_ids: &[],
                },
            )
            .await
            .unwrap();
        let body = json!({ "expected_revision": expected_revision }).to_string();
        let response = crate::router(app.clone())
            .oneshot(
                axum::http::Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v3/models/agents/{id}"))
                    .header("cookie", format!("v3_session={}", browser.token))
                    .header("x-csrf-token", browser.csrf.clone())
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(body.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        // A widget credential of the member on this agent never reaches agent routes.
        let member_generation =
            app.store.account_by_id(&member).await.unwrap().unwrap()["generation"].clone();
        let token = format!("{}{}", crate::uuid(), crate::uuid());
        let credential_key = format!("embed:credential:{}", crate::digest(&json!(token)));
        app.store
            .put(
                &credential_key,
                &json!({"id":"delete-widget","credential_key":credential_key,"agent_id":id,
                    "origin":"https://example.com","revision":1,"user_id":member,
                    "generation":member_generation,"expires":crate::now()+3600}),
            )
            .await
            .unwrap();
        let response = crate::router(app.clone())
            .oneshot(
                axum::http::Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v3/models/agents/{id}"))
                    .header("authorization", format!("Bearer {token}"))
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(
            matches!(
                response.status(),
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
            ),
            "{}",
            response.status()
        );
        assert_eq!(app.store.model_catalog_of(&owner_id).await.unwrap(), before);

        // Its guests' archived chats in the owner's store go with it; another agent's stay.
        let owner_store = app.store.for_user(&owner_id).await.unwrap();
        let (gone, kept) = ("a".repeat(64), "b".repeat(64));
        for (archive, agent) in [(&gone, id.as_str()), (&kept, "shared_default")] {
            let bytes = owner_store
                .write_guest_archive(archive, &json!({"messages":[]}))
                .await
                .unwrap();
            sqlx::query("INSERT INTO guest_archives(id,agent_id,guest,summary,messages,archived_at,delete_after,bytes) VALUES(?,?,'Guest 1',x'00',0,1,2,?)")
                .bind(archive)
                .bind(agent)
                .bind(i64::try_from(bytes).unwrap())
                .execute(&owner_store.pool)
                .await
                .unwrap();
        }
        // An alert about a chat of the agent whose own row is gone already.
        let mut connection = app.store.app_pool.acquire().await.unwrap();
        webagent_notifications::help_alerts::put(
            &mut connection,
            "chat",
            &member,
            "request",
            &id,
            &visitor,
            1,
        )
        .await
        .unwrap();
        drop(connection);
        // Allowed: the owner. The roster and its grants go; other agents' records stay.
        // Adding the member and the visitor moved the agent's revision.
        let Json(deleted) = delete_agent(
            State(app.clone()),
            Extension(owner),
            Path(id.clone()),
            Json(ArchiveChange {
                expected_revision: status(&view).await,
            }),
        )
        .await
        .unwrap();
        assert_eq!(deleted["deleted"], true);
        let alerts = webagent_notifications::help_alerts::for_agent(&app.store.app_pool, &id, 1)
            .await
            .unwrap();
        assert!(alerts.is_empty());
        assert!(!owner_store.has_guest_archive(&gone).await.unwrap());
        let folder = owner_store
            .root
            .join("user_data")
            .join(&owner_id)
            .join("guest-archives");
        assert!(!folder.join(format!("{gone}.bin")).exists());
        assert!(owner_store.has_guest_archive(&kept).await.unwrap());
        assert!(owner_store
            .read_guest_archive(&kept)
            .await
            .unwrap()
            .is_some());
        let after = app.store.model_catalog_of(&owner_id).await.unwrap();
        assert_eq!(after.revision, before.revision + 1);
        assert!(!after.agent_models.contains_key(&id));
        assert!(!after.entries["own"].allowed_agents.contains(&id));
        assert!(!after.connections["own"].allowed_agents.contains(&id));
        assert_eq!(
            app.store.model_catalog_of("admin").await.unwrap(),
            admin_before
        );
        // Nothing left to remove: no new revision.
        assert!(app
            .store
            .remove_agent_from_catalog(&id)
            .await
            .unwrap()
            .is_none());
    }
    /// #432: an appointed agent administrator (member with agent_administrator) of an ordinary
    /// owner's agent may manage it (identity GET) while the owner is active, is refused once the
    /// owner is suspended, and may manage it again after the owner is reactivated.
    #[tokio::test]
    async fn an_appointed_administrator_cannot_manage_while_the_owner_is_suspended() {
        let (_root, app) = fixture().await;
        let owner = tenant_user(&app, "blocked-owner").await;
        let manager = tenant_user(&app, "blocked-manager").await;
        let Json(created) = create_agent(
            State(app.clone()),
            Extension(json!({"_user_id":owner})),
            Json(NewAgent {
                client_request_id: "blocked-agent".into(),
                name: "Blocked agent".into(),
                description: None,
            }),
        )
        .await
        .unwrap();
        let id = created["id"].as_str().unwrap().to_owned();
        app.store
            .assign_agent_membership(
                &owner,
                &manager,
                &id,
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
                    .update_account_access(
                        &owner,
                        revision,
                        status,
                        app.store.full_user_tier().await,
                    )
                    .await
                    .unwrap();
            }
        };
        let caller = json!({"_user_id":manager});
        assert!(identity(app.clone(), caller.clone(), id.clone())
            .await
            .is_ok());
        set_owner(crate::access::AccountStatus::Suspended).await;
        let refused = identity(app.clone(), caller.clone(), id.clone()).await;
        assert_eq!(refused.err().map(|e| e.0), Some(StatusCode::FORBIDDEN));
        set_owner(crate::access::AccountStatus::Active).await;
        assert!(identity(app.clone(), caller, id).await.is_ok());
    }
}
#[cfg(test)]
mod manager_identity_tests {
    use super::*;
    #[tokio::test]
    async fn only_a_manager_of_the_agent_tests_messages_and_a_limited_number_a_day() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let account = app
            .store
            .create_user_account("visitor", "long-hash-placeholder")
            .await
            .unwrap();
        let ask = |user: &str, criteria: &str, message: &str| {
            let body = json!({"criteria":criteria,"message":message,"earlier":[{"from":"agent","text":"Which color?"}]});
            try_review(
                State(app.clone()),
                Extension(json!({"_user_id":user})),
                Path("shared_default".into()),
                Json(serde_json::from_value(body).unwrap()),
            )
        };
        let outsider = account["user_id"].as_str().unwrap();
        let refused = ask(outsider, "Clothing", "blue").await.unwrap_err();
        assert_eq!(refused.0, StatusCode::FORBIDDEN);
        for (criteria, message) in [(" ", "blue"), ("Clothing", " ")] {
            let refused = ask("admin", criteria, message).await.unwrap_err();
            assert_eq!(refused.0, StatusCode::BAD_REQUEST);
        }
        let now = webagent_host_core::now();
        let most = webagent_manager::limits::Limits::default().tests_per_day;
        for _ in 0..most {
            let key = "trial-review:shared_default:admin".to_owned();
            app.login_attempts.hit_shared(key, most, 86_400, now).await;
        }
        let refused = ask("admin", "Clothing", "blue").await.unwrap_err();
        assert_eq!(refused.0, StatusCode::TOO_MANY_REQUESTS);
    }
    /// Only those who may edit the agent see its reviewed messages and mark a refusal.
    #[tokio::test]
    async fn only_a_manager_of_the_agent_sees_and_marks_reviewed_messages() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let account = app
            .store
            .create_user_account("visitor", "long-hash-placeholder")
            .await
            .unwrap();
        let outsider = account["user_id"].as_str().unwrap().to_owned();
        let record = json!({"id":"refused","session_id":"s","agent_id":"shared_default",
            "status":"unacceptable"});
        webagent_store_host::review_outcome::record(&app.store, &record).await;
        let list = |user: &str| {
            reviews(
                State(app.clone()),
                Extension(json!({"_user_id":user})),
                Path("shared_default".into()),
                Query(ReviewsPage { before: None }),
            )
        };
        let mark = |user: &str, row: i64, wrong: bool| {
            mark_review(
                State(app.clone()),
                Extension(json!({"_user_id":user})),
                Path(("shared_default".into(), row)),
                Json(ReviewMark { wrong }),
            )
        };
        assert_eq!(list(&outsider).await.unwrap_err().0, StatusCode::FORBIDDEN);
        let seen = list("admin").await.unwrap().0;
        let row = seen["messages"][0]["id"].as_i64().unwrap();
        let refused = mark(&outsider, row, true).await.unwrap_err();
        assert_eq!(refused.0, StatusCode::FORBIDDEN);
        assert_eq!(list("admin").await.unwrap().0["counts"]["wrong"], 0);
        for (wrong, count) in [(true, 1), (false, 0)] {
            assert_eq!(
                mark("admin", row, wrong).await.unwrap().0["wrong"],
                json!(wrong)
            );
            let seen = list("admin").await.unwrap().0;
            assert_eq!(seen["messages"][0]["wrong"], json!(wrong));
            assert_eq!(seen["counts"]["wrong"], count);
        }
        let missing = mark("admin", row + 1, true).await.unwrap_err();
        assert_eq!(missing.0, StatusCode::NOT_FOUND);
    }
    #[tokio::test]
    async fn manager_identity_is_off_by_default_scoped_and_revision_fenced() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let identity = json!({"_user_id":"admin"});
        let before = identity_get(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(
            before["manager_incoming_message"],
            json!({"enabled":false,"criteria":"","review_staff":false,"rejection":"","allow_unreviewed":false,"attachments":"review","limits":{}})
        );
        let revision = before["revision"].as_i64().unwrap();
        let body = |revision, criteria: &str| {
            serde_json::from_value::<IdentityUpdate>(json!({
            "revision":revision,"manager_incoming_message":{"enabled":true,"criteria":criteria}}))
            .unwrap()
        };
        assert!(identity_put(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
            Json(body(revision, " "))
        )
        .await
        .is_err());
        let saved = identity_put(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
            Json(body(revision, "Clothing questions only")),
        )
        .await
        .unwrap()
        .0;
        let reloaded = identity_get(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(saved, reloaded);
        // Criteria are stored in the agent's own record, not a shared prompt file.
        assert!(!app.store.root.join("config/prompts.json").exists());
        assert_eq!(
            reloaded["manager_incoming_message"]["criteria"],
            "Clothing questions only"
        );
        assert_eq!(
            identity_put(
                State(app.clone()),
                Extension(identity.clone()),
                Path("shared_default".into()),
                Json(body(revision, "Stale"))
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::CONFLICT
        );
        let user = app
            .store
            .create_user_account("manager-setting-outsider", "fixture-only-password")
            .await
            .unwrap();
        assert_eq!(
            identity_put(
                State(app.clone()),
                Extension(json!({"_user_id":user["user_id"]})),
                Path("shared_default".into()),
                Json(body(revision + 1, "Forbidden"))
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::FORBIDDEN
        );
        assert!(identity_put(
            State(app.clone()),
            Extension(identity),
            Path("shared_default".into()),
            Json(body(revision + 1, &"x".repeat(8193)))
        )
        .await
        .is_err());
    }
}

#[cfg(test)]
mod manager_disabled_prompt_tests {
    use super::*;
    use crate::model_selection::ModelSelectionStoreExt;
    #[tokio::test]
    async fn save_criteria_while_off_without_a_review_model_and_reload_from_the_agent_record() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let identity = json!({"_user_id":"admin"});
        let mut catalog = app.store.model_catalog_of("admin").await.unwrap();
        catalog
            .agent_models
            .get_mut("shared_default")
            .unwrap()
            .roles
            .remove(&crate::model_selection::ModelRole::Standard);
        app.store
            .put("model_catalog", &serde_json::to_value(catalog).unwrap())
            .await
            .unwrap();
        let before = identity_get(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
        )
        .await
        .unwrap()
        .0;
        let body=serde_json::from_value::<IdentityUpdate>(json!({
            "revision":before["revision"],"manager_incoming_message":{"enabled":false,"criteria":"Clothing store questions","review_staff":true,"rejection":"Ask about clothes.","allow_unreviewed":true,"attachments":"refuse","limits":{"at_once":7}}})).unwrap();
        let saved = identity_put(
            State(app.clone()),
            Extension(identity.clone()),
            Path("shared_default".into()),
            Json(body),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(
            saved["manager_incoming_message"],
            json!({"enabled":false,"criteria":"Clothing store questions","review_staff":true,"rejection":"Ask about clothes.","allow_unreviewed":true,"attachments":"refuse","limits":{"at_once":7}})
        );
        let reload = identity_get(
            State(app.clone()),
            Extension(identity),
            Path("shared_default".into()),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(
            reload["manager_incoming_message"]["criteria"],
            "Clothing store questions"
        );
        assert_eq!(reload["manager_incoming_message"]["enabled"], false);
        assert_eq!(
            reload["manager_incoming_message"],
            saved["manager_incoming_message"]
        );
        let store = app.store.for_agent("shared_default").await.unwrap();
        let raw: Vec<u8> =
            sqlx::query_scalar("SELECT metadata FROM agents WHERE id='shared_default'")
                .fetch_one(&store.agent_pool)
                .await
                .unwrap();
        assert_eq!(
            store.unseal(&raw).unwrap()["manager_incoming_message"]["criteria"],
            "Clothing store questions"
        );
    }
}

/// Makes sure test account `user` owns its test agent (Diagnostics `test_login`), creating it
/// through the ordinary agent creation as that account; returns the agent's id. A repeat call
/// returns the same agent (the creation receipt is keyed by owner and request id). Callers pass
/// only test accounts, so real people never get one.
pub(crate) async fn ensure_test_agent(app: &App, user: &str) -> anyhow::Result<String> {
    let identity = json!({"_user_id": user});
    let bridge = super_bridge::Bridge {
        app,
        identity: &identity,
    };
    let service = webagent_agents::service::Service {
        storage: &super_bridge::AgentsPort(&app.store),
        access: &bridge,
        effects: &bridge,
        gate: app.gate.as_ref(),
    };
    let request = NewAgent {
        client_request_id: "test-agent".into(),
        name: "Test agent".into(),
        description: Some("Test data for test_login checks; not a real agent".into()),
    };
    let created = service.create(&request, crate::now() as i64).await?;
    created["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("Test agent unavailable"))
}
