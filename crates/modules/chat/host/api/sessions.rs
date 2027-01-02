//! Chat-owned session HTTP handlers: search, list, create, metadata, mode selection, read cursor and lifecycle.
use super::*;
use crate::store::session::ChatSessionStoreExt;
use crate::store::session::FollowupQueueStoreExt;
use crate::store::StoreRootExt;
use webagent_access::chat_people;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_chat::controls::Action;
use webagent_chat_host_storage::{
    held_notices, ArtifactStore, HeldNotices, SessionSearch, SharedChatStore, TaskListStore,
};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SessionSearchArgs {
    q: String,
    status: Option<String>,
    limit: Option<usize>,
    continuation: Option<String>,
}
pub(crate) async fn session_search_scoped(
    app: App,
    args: SessionSearchArgs,
    agent: Option<&str>,
) -> Api {
    let mut page = app
        .store
        .search_private_sessions_scoped(
            &args.q,
            args.status.as_deref().unwrap_or("active"),
            args.limit.unwrap_or(20),
            args.continuation.as_deref(),
            agent,
        )
        .await
        .map_err(|error| {
            if error
                .downcast_ref::<crate::store::search::InvalidSearch>()
                .is_some()
            {
                bad("Invalid or expired search parameters/continuation")
            } else {
                ApiError::from(error)
            }
        })?;
    let mut results = Vec::new();
    let mut admitted = std::collections::HashMap::new();
    for hit in page["results"].as_array().unwrap() {
        let agent = hit["agent_id"].as_str().unwrap_or("shared_default");
        let allowed = if let Some(allowed) = admitted.get(agent) {
            *allowed
        } else {
            let allowed = app
                .store
                .live_access(app.store.current_user_id(), agent)
                .await
                .map(|a| a.admitted())
                .unwrap_or(false);
            admitted.insert(agent.to_owned(), allowed);
            allowed
        };
        if allowed {
            results.push(hit.clone());
        }
    }
    page["results"] = json!(results);
    page["server_time"] = json!(now());
    Ok(Json(page))
}
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct SessionListArgs {
    pub status: Option<String>,
    /// One page of at most `limit` rows (1–100) from `offset`; without it, every row.
    pub limit: Option<usize>,
    pub offset: Option<usize>,
    /// Only this agent's sessions.
    pub agent: Option<String>,
    /// The layout drawing the list: adds each listed agent's session menu and swipe buttons.
    pub profile: Option<String>,
    /// The session shelf's reading: the groups (`webagent_chat::session::GROUPS`, comma-separated)
    /// to give rows for, `limit` (1-500) from `offset` each. Every group's count always comes.
    pub groups: Option<String>,
    /// With `groups`: agents whose sessions are left out, comma-separated.
    pub without: Option<String>,
}
/// The session menu and swipe buttons of every agent in `list`, as `actor`'s level there has
/// them: `{agent: {menu: [...], swipe: [...]}}`. Someone in a shared chat who is not a member of
/// its agent is a visitor there.
pub(crate) async fn row_controls(
    app: &App,
    actor: &str,
    list: &[Value],
    profile: &str,
) -> std::result::Result<Value, ApiError> {
    use webagent_chat::controls::Viewer;
    if !webagent_webapp::web_config::PROFILES.contains(&profile) {
        return Err(bad("profile must be desktop, mobile or widget"));
    }
    let agents: std::collections::BTreeSet<&str> = list
        .iter()
        .map(|row| row["agent_id"].as_str().unwrap_or("shared_default"))
        .collect();
    let mut found = serde_json::Map::new();
    for agent in agents {
        let viewer = match app.store.live_access(actor, agent).await {
            Ok(access) if access.admitted() => Viewer::of(&access),
            _ => Viewer::visitor(),
        };
        let chat = crate::chat_config::chat(&app.store, agent).await?;
        let held = chat.held(&viewer);
        found.insert(agent.to_owned(), chat.row_controls(profile, &held)?);
    }
    Ok(Value::Object(found))
}
fn agent_of(row: &Value) -> &str {
    row["agent_id"].as_str().unwrap_or("shared_default")
}
/// The caller's own chats for a list, and those of agents they may no longer use, which only the
/// shared-chat directory can still open for them.
#[derive(Default)]
struct OwnRows {
    rows: Vec<Value>,
    refused: Vec<String>,
}
/// The caller's own list rows with one status, in list order: chats of agents they may use, for
/// `agent` alone when given. Sub-agent sessions are left out: their parent chat's Sub-agents row
/// opens them.
async fn own_rows(
    app: &App,
    archived: bool,
    agent: Option<&str>,
    without: &[&str],
) -> std::result::Result<OwnRows, ApiError> {
    let actor = crate::shared_chat::actor(app);
    // Access is decided once per agent: a list holds many sessions of a few agents.
    let mut admitted = std::collections::HashMap::new();
    let mut allowed = Vec::new();
    let mut refused = Vec::new();
    for row in app.store.ordered_visible_sessions_status(archived).await? {
        let of = agent_of(&row);
        if !row["parent_session_id"].as_str().is_none_or(str::is_empty)
            || agent.is_some_and(|agent| of != agent)
            || without.contains(&of)
        {
            continue;
        }
        let allowed_agent = match admitted.get(of) {
            Some(allowed) => *allowed,
            None => {
                let allowed = app
                    .store
                    .live_access(actor, of)
                    .await
                    .is_ok_and(|a| a.admitted());
                admitted.insert(of.to_owned(), allowed);
                allowed
            }
        };
        if allowed_agent {
            allowed.push(row);
        } else if let Some(id) = row["id"].as_str() {
            refused.push(id.to_owned());
        }
    }
    mark_shared_with(app, &mut allowed).await?;
    Ok(OwnRows {
        rows: allowed,
        refused,
    })
}
/// The list rows of other people's chats the caller may see, with one status or (`None`) both.
/// The directory also names the caller's own chats; [`own_rows`] already decided those from the
/// caller's own records, so only the ones it `refused` are opened here.
async fn others_rows(
    app: &App,
    refused: &[String],
    archived: Option<bool>,
    agent: Option<&str>,
) -> std::result::Result<Vec<Value>, ApiError> {
    let actor = crate::shared_chat::actor(app);
    let mut entries = app.store.shared_sessions_for(actor).await?;
    if actor == app.store.current_user_id() {
        entries.retain(|entry| {
            entry["owner_id"] != actor || refused.iter().any(|id| entry["session_id"] == *id)
        });
    }
    Ok(directory_rows(app, &entries, archived, agent).await?)
}
/// Main Chat, pins, then the most recently active.
fn list_order(a: &Value, b: &Value) -> std::cmp::Ordering {
    (b["main_chat"] == true)
        .cmp(&(a["main_chat"] == true))
        .then_with(|| b["pinned"].as_bool().cmp(&a["pinned"].as_bool()))
        .then_with(|| recent_order(a, b))
}
/// The most recently active first.
fn recent_order(a: &Value, b: &Value) -> std::cmp::Ordering {
    b["last_active_at"]
        .as_i64()
        .cmp(&a["last_active_at"].as_i64())
        .then_with(|| a["id"].as_str().cmp(&b["id"].as_str()))
}
/// `at` + `limit` rows of `list`, and where the next page starts.
fn page_of(list: Vec<Value>, offset: usize, limit: Option<usize>) -> (Vec<Value>, Option<usize>) {
    let end = limit.map_or(list.len(), |limit| {
        offset.saturating_add(limit).min(list.len())
    });
    let next = (end < list.len()).then_some(end);
    (list.into_iter().take(end).skip(offset).collect(), next)
}
/// The session list (the chat's session shelf, the widget): Main Chat, pins, then the most
/// recently active, whole or one page at a time, optionally for one agent.
pub(crate) async fn sessions(State(app): State<App>, Query(args): Query<SessionListArgs>) -> Api {
    if args.groups.is_some() {
        return session_groups(app, args).await;
    }
    if args.without.is_some() {
        return Err(bad("without needs groups"));
    }
    let archived = match args.status.as_deref().unwrap_or("active") {
        "active" => false,
        "archived" => true,
        _ => return Err(bad("Invalid session status")),
    };
    if args.limit.is_some_and(|limit| !(1..=100).contains(&limit)) {
        return Err(bad("Invalid session list limit"));
    }
    let actor = crate::shared_chat::actor(&app);
    let agent = args.agent.as_deref();
    let own = own_rows(&app, archived, agent, &[]).await?;
    let mut list = own.rows;
    list.extend(others_rows(&app, &own.refused, Some(archived), agent).await?);
    list.sort_by(list_order);
    let (mut list, next_offset) = page_of(list, args.offset.unwrap_or(0), args.limit);
    add_live_runs(&app, &mut list).await?;
    let mut page = json!({"next_offset":next_offset,"flags":flag_catalog(),"server_time":now()});
    if let Some(profile) = args.profile.as_deref() {
        page["row_controls"] = row_controls(&app, actor, &list, profile).await?;
    }
    page["sessions"] = json!(list);
    Ok(Json(page))
}
/// The shelf's reading of the session list: how many sessions each group holds, and one page of
/// rows for the groups it draws open, so the shelf loads only what it shows.
async fn session_groups(app: App, args: SessionListArgs) -> Api {
    use webagent_chat::session::{row_group, GROUPS};
    let named = |list: &Option<String>| -> Vec<String> {
        list.iter()
            .flat_map(|list| list.split(','))
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let wanted = named(&args.groups);
    if wanted.iter().any(|group| !GROUPS.contains(&group.as_str())) {
        return Err(bad("Unknown session group"));
    }
    if args.status.is_some() {
        return Err(bad("groups and status cannot be combined"));
    }
    let limit = args.limit.unwrap_or(30);
    if !(1..=500).contains(&limit) {
        return Err(bad("Invalid session list limit"));
    }
    let without = named(&args.without);
    let without: Vec<&str> = without.iter().map(String::as_str).collect();
    let agent = args.agent.as_deref();
    let mut own = own_rows(&app, false, agent, &without).await?;
    let archived = own_rows(&app, true, agent, &without).await?;
    own.refused.extend(archived.refused);
    let mut rows = own.rows;
    rows.extend(archived.rows);
    rows.extend(
        others_rows(&app, &own.refused, None, agent)
            .await?
            .into_iter()
            .filter(|row| !without.contains(&agent_of(row))),
    );
    rows.sort_by(list_order);
    let mut found: std::collections::BTreeMap<&str, Vec<Value>> =
        GROUPS.iter().map(|group| (*group, Vec::new())).collect();
    let mut keep = |group: &'static str, row: Value| {
        found.entry(group).or_default().push(row);
    };
    for row in rows {
        let group = row_group(&row);
        if !matches!(group, "settled" | "archived") {
            keep("list", row.clone());
        }
        keep(group, row);
    }
    let actor = crate::shared_chat::actor(&app);
    let mut controls = serde_json::Map::new();
    let mut groups = serde_json::Map::new();
    for (group, mut rows) in found {
        let mut entry = json!({"count": rows.len()});
        if wanted.iter().any(|name| name == group) {
            // Pins lead the working sections; Main Chats and archived rows go by time alone.
            if matches!(group, "main" | "archived") {
                rows.sort_by(recent_order);
            }
            let (mut rows, next) = page_of(rows, args.offset.unwrap_or(0), Some(limit));
            add_live_runs(&app, &mut rows).await?;
            if let Some(profile) = args.profile.as_deref() {
                if let Value::Object(more) = row_controls(&app, actor, &rows, profile).await? {
                    controls.extend(more);
                }
            }
            entry["next_offset"] = json!(next);
            entry["sessions"] = json!(rows);
        }
        groups.insert(group.to_owned(), entry);
    }
    let mut page = json!({"groups":groups,"flags":flag_catalog(),"server_time":now()});
    if args.profile.is_some() {
        page["row_controls"] = Value::Object(controls);
    }
    Ok(Json(page))
}
/// What a section heading's menu does to every session of its group.
#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GroupAction {
    Settle,
    Unsettle,
    Archive,
    Unarchive,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GroupChange {
    pub action: GroupAction,
    pub group: String,
    /// The same filters the list was read with.
    pub agent: Option<String>,
    #[serde(default)]
    pub without: Vec<String>,
    /// Sessions an earlier call of the same change could not do.
    #[serde(default)]
    pub skip: Vec<String>,
}
/// The caller's own sessions `change` still has to reach, with their revisions. Main Chats and
/// other people's chats are never among them.
pub(crate) async fn group_targets(
    app: &App,
    change: &GroupChange,
) -> std::result::Result<Vec<(String, u64)>, ApiError> {
    use webagent_chat::session::{row_group, GROUPS};
    if !GROUPS.contains(&change.group.as_str()) || matches!(change.group.as_str(), "main" | "list")
    {
        return Err(bad("Unknown session group"));
    }
    let without: Vec<&str> = change.without.iter().map(String::as_str).collect();
    let archived = change.group == "archived";
    let own = own_rows(app, archived, change.agent.as_deref(), &without).await?;
    Ok(own
        .rows
        .iter()
        .filter(|row| row_group(row) == change.group && row["main_chat"] != true)
        .filter(|row| match change.action {
            GroupAction::Settle => row["settled"] != true,
            GroupAction::Unsettle => row["settled"] == true,
            GroupAction::Archive => !archived && row["can_delete"] != false,
            GroupAction::Unarchive => archived,
        })
        .filter_map(|row| {
            let id = row["id"].as_str()?;
            let revision = row["metadata_revision"].as_u64()?;
            (!change.skip.iter().any(|skip| skip == id)).then(|| (id.to_owned(), revision))
        })
        .collect())
}
/// Marks the caller's own chats in `rows` that somebody else has joined: `shared_with`.
pub(crate) async fn mark_shared_with(app: &App, rows: &mut [Value]) -> anyhow::Result<()> {
    let joined = app
        .store
        .shared_joined_chats(app.store.current_user_id())
        .await?;
    for row in rows {
        if row["id"].as_str().is_some_and(|id| joined.contains(id)) {
            row["shared_with"] = json!(true);
        }
    }
    Ok(())
}
/// The list rows of the chats `entries` of the shared-chat directory names, as the caller sees
/// them: chats they may open, with content, that are not sub-agent chats, active or archived ones
/// or (`None`) both, optionally of one agent. Somebody else's chat names its owner and cannot be deleted.
pub(crate) async fn directory_rows(
    app: &App,
    entries: &[Value],
    archived: Option<bool>,
    agent: Option<&str>,
) -> anyhow::Result<Vec<Value>> {
    let actor = crate::shared_chat::actor(app);
    let mut rows = Vec::new();
    for entry in entries {
        let Some(sid) = entry["session_id"].as_str() else {
            continue;
        };
        let Ok(scoped) = crate::shared_chat::scope(app.clone(), sid).await else {
            continue;
        };
        if scoped
            .store
            .get(&key("session", sid))
            .await?
            .is_some_and(|s| webagent_storage::revisions::unlisted(&s))
        {
            continue;
        }
        let mut row = crate::shared_chat::session_row(&scoped, sid).await?;
        if archived.is_some_and(|archived| (row["status"] == "archived") != archived)
            || row["parent_session_id"]
                .as_str()
                .is_some_and(|parent| !parent.is_empty())
            || agent
                .is_some_and(|agent| row["agent_id"].as_str().unwrap_or("shared_default") != agent)
        {
            continue;
        }
        if row["main_chat"] != true
            && !row["outside_agent"].is_object()
            && !scoped.store.session_has_content(sid).await?
        {
            continue;
        }
        row["shared"] = json!(true);
        row["owner_id"] = entry["owner_id"].clone();
        if let Some(owner) = entry["owner_id"].as_str().filter(|owner| *owner != actor) {
            row["owner_name"] = json!(crate::shared_chat::owner_name(&app.store, owner).await?);
            row["can_delete"] = json!(false);
        }
        rows.push(row);
    }
    Ok(rows)
}
/// Give each row whose newest run is live that run's start time and latest activity
/// counts, for the row's bottom line. Shared rows are skipped.
pub(crate) async fn add_live_runs(app: &App, list: &mut [Value]) -> anyhow::Result<()> {
    for row in list.iter_mut() {
        let live = matches!(
            row["run_status"].as_str(),
            Some(
                "running"
                    | "queued"
                    | "waiting_approval"
                    | "waiting_external"
                    | "recovery"
                    | "ready"
            )
        );
        if let (true, false, Some(sid)) = (live, row["shared"] == true, row["id"].as_str()) {
            let summary = app.store.live_run_summary(&sid.to_owned()).await?;
            row["run_started_at"] = summary["run_started_at"].clone();
            row["activity_counts"] = summary["activity_counts"].clone();
        }
    }
    Ok(())
}
/// Each flag's label, colour role and tooltip, from closing_status.json, for the list chips.
pub(crate) fn flag_catalog() -> Value {
    crate::gate_registry::closing_config().map_or(json!([]), |config| json!(config.flags))
}
pub(crate) async fn patch_session_api(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(body): Json<crate::store::session::SessionPatch>,
) -> Api {
    use crate::store::session::SessionPatchOutcome;
    // The agent reads titles in chat lists, searches and notices.
    if let Some(title) = body.title.as_deref() {
        crate::manager::admit_text(&app, &id, title).await?;
    }
    match app.store.patch_session(&id, &body).await? {
        SessionPatchOutcome::Saved(value) => Ok(Json(value)),
        SessionPatchOutcome::NotFound => {
            Err(ApiError(StatusCode::NOT_FOUND, "Session not found".into()))
        }
        SessionPatchOutcome::Conflict(message) => Err(conflict(message)),
        SessionPatchOutcome::Invalid(message) => Err(bad(message)),
    }
}
pub(crate) async fn create_session(State(app): State<App>, Json(body): Json<Value>) -> Api {
    let request_id = required(&body, "client_request_id", 128)?;
    let supplied = match body.get("title") {
        None | Some(Value::Null) => None,
        Some(Value::String(title)) => Some(title.trim()),
        Some(_) => return Err(bad("Invalid session title")),
    }
    .filter(|title| !title.is_empty());
    let title = supplied.unwrap_or("New chat");
    if title.len() > 200 || title.chars().any(char::is_control) {
        return Err(bad("Invalid session title"));
    }
    if supplied.is_some() {
        // The agent reads titles in chat lists, searches and notices.
        let agent = body["agent_id"].as_str().unwrap_or("shared_default");
        let actor = app.store.current_user_id();
        // A failed access check refuses: the title must never go on without its own check.
        app.store
            .live_access(actor, agent)
            .await
            .map_err(|_| ApiError(StatusCode::FORBIDDEN, "Agent unavailable".into()))?;
        crate::manager::admit_agent_text(&app, agent, actor, title).await?;
    }
    let _guard = app.gate.lock().await;
    let receipt_key = format!("receipt:session:{request_id}");
    if let Some(receipt) = app.store.get(&receipt_key).await? {
        if receipt["digest"] != digest(&body) {
            return Err(conflict("Request identifier reused with different input"));
        }
        finish_session_creation(&app.store, &receipt["result"]).await?;
        return Ok(Json(receipt["result"].clone()));
    }
    let unnamed = body.get("title").is_none_or(|title| {
        title.is_null() || title.as_str().is_some_and(|text| text.trim().is_empty())
    });
    // Creating a chat reuses the caller's untouched one for that agent instead of leaving
    // another blank one (user decision 11-27): by default, for every caller, so drafts never
    // pile up against the chat limit. `reuse_draft` is no longer read (older clients still
    // send it). A new `client_request_id` therefore returns the same draft until it has a
    // message; a named chat or a requested privacy still starts a new one.
    let callback_prepared =
        crate::api::notifications::session_callbacks::prepare(&app, body.get("callback"))?;
    let draft_reuse = callback_prepared.is_none()
        && unnamed
        && body.get("expected_conversation_privacy").is_none();
    if draft_reuse {
        let agent_id = body
            .get("agent_id")
            .and_then(Value::as_str)
            .unwrap_or("shared_default");
        let admitted = app
            .store
            .live_access(app.store.current_user_id(), agent_id)
            .await
            .is_ok_and(|access| access.admitted());
        let draft = if admitted {
            app.store.reusable_draft_session(agent_id).await?
        } else {
            None
        };
        if let Some(existing) = draft {
            // As a fresh creation and a receipt replay: the chat is in the application directory
            // before its id is handed out (a draft whose registration failed would otherwise
            // send its first message to a "not found").
            finish_session_creation(&app.store, &existing).await?;
            return Ok(Json(existing));
        }
    }
    let prepared = prepare_session(&app, &body).await?;
    let mut docs = prepared.docs;
    docs.push((
        receipt_key,
        json!({"digest":digest(&body),"result":prepared.result}),
    ));
    app.store
        .atomic_docs_event(
            docs,
            prepared.result["id"].as_str().unwrap(),
            "session_created",
            &prepared.result,
        )
        .await?;
    finish_session_creation(&app.store, &prepared.result).await?;
    let mut result = prepared.result;
    if let Some(callback_prepared) = callback_prepared {
        let session_id = result["id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Session creation result has no id"))?;
        result["callback"] = crate::api::notifications::session_callbacks::create(
            &app,
            session_id,
            &callback_prepared,
        )
        .await?;
    }
    Ok(Json(result))
}
/// Finalize the app-directory projection on fresh creation and receipt replay.
/// The owner-plane commit is already durable: never create a second session to recover it.
pub(crate) async fn finish_session_creation(
    store: &Store,
    result: &Value,
) -> std::result::Result<(), ApiError> {
    let sid = result["id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("Session creation receipt has no session ID"))?;
    let agent = result["agent_id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("Session creation receipt has no agent ID"))?;
    let mut retry_busy = true;
    loop {
        match store
            .register_shared_session(store.current_user_id(), sid, agent)
            .await
        {
            Ok(()) => return Ok(()),
            Err(error) => {
                let code = error
                    .downcast_ref::<sqlx::Error>()
                    .and_then(|e| e.as_database_error())
                    .and_then(|e| e.code())
                    .map(|v| v.into_owned());
                let busy = code
                    .as_deref()
                    .and_then(|v| v.parse::<u32>().ok())
                    .is_some_and(|v| matches!(v & 255, 5 | 6));
                if busy && retry_busy {
                    retry_busy = false;
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                    continue;
                }
                // Only fixed classifications reach logs; SQL text and session content stay private.
                tracing::warn!(
                    operation = "session_directory_registration",
                    error_kind = if busy {
                        "sqlite_busy"
                    } else if code.is_some() {
                        "sqlite_database"
                    } else {
                        "storage"
                    },
                    "Saved session directory finalization incomplete"
                );
                diagnostics::backend_error();
                return Err(ApiError(StatusCode::SERVICE_UNAVAILABLE,
                    "Session saved, but directory registration is unavailable. Retry with the same client_request_id.".into()));
            }
        }
    }
}
pub(crate) struct PreparedSession {
    pub docs: Vec<(String, Value)>,
    pub value: Value,
    pub result: Value,
}
pub(super) async fn prepare_session(
    app: &App,
    body: &Value,
) -> std::result::Result<PreparedSession, ApiError> {
    prepare_session_id(app, body, None).await
}
pub(crate) async fn prepare_session_id(
    app: &App,
    body: &Value,
    id: Option<String>,
) -> std::result::Result<PreparedSession, ApiError> {
    prepare_session_for(app, body, id, false).await
}
/// A session with the assigned Designer agent, for the designer route only (it marks the session hidden).
pub(crate) async fn prepare_designer_session(
    app: &App,
    designer: &str,
) -> std::result::Result<PreparedSession, ApiError> {
    prepare_session_for(app, &json!({"agent_id": designer}), None, true).await
}
/// Every way a session is made (the sessions route, delegation and start_session tools, Main Chat, widgets, module
/// sessions) comes here; only the designer route may start one with the assigned Designer agent.
async fn prepare_session_for(
    app: &App,
    body: &Value,
    id: Option<String>,
    designer: bool,
) -> std::result::Result<PreparedSession, ApiError> {
    let supplied = match body.get("title") {
        None | Some(Value::Null) => None,
        Some(Value::String(title)) => Some(title.trim()),
        Some(_) => return Err(bad("Invalid session title")),
    }
    .filter(|title| !title.is_empty());
    let title = supplied.unwrap_or("New chat");
    if title.len() > 200 || title.chars().any(char::is_control) {
        return Err(bad("Invalid session title"));
    }
    let agent_id = body
        .get("agent_id")
        .map(|v| v.as_str().ok_or_else(|| bad("Invalid agent ID")))
        .transpose()?
        .unwrap_or("shared_default");
    // The designer route's own hidden chat with the built-in Designer: the person is let in at its
    // Member level, as `chat_access::live_access` does for the chat's runs.
    let user = app.store.current_user_id();
    let access = if designer && agent_id == webagent_configuration::designer::AGENT {
        app.store.designer_member_access(user, agent_id).await
    } else {
        app.store.live_access(user, agent_id).await
    }
    .map_err(|_| ApiError(StatusCode::FORBIDDEN, "Agent unavailable".into()))?;
    if !access.admitted() {
        return Err(ApiError(StatusCode::FORBIDDEN, "Agent unavailable".into()));
    }
    if crate::api::designer::refuses_session(
        webagent_configuration::designer::assigned().as_deref(),
        agent_id,
        designer,
    ) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            crate::api::designer::NOT_HERE.into(),
        ));
    }
    // The built-in Designer's hidden chats are bounded by its message limits and the unused-chat erase, not by the
    // person's chat limit, so ordinary chats never lock someone out of the Chat designer. Every other path keeps it.
    let built_in_designer = designer && agent_id == webagent_configuration::designer::AGENT;
    if !built_in_designer && app.store.live_session_count().await? >= access.max_sessions() as usize
    {
        return Err(conflict("Session limit reached"));
    }
    let agent_store = app
        .store
        .for_agent(agent_id)
        .await
        .map_err(|_| bad("Agent not found"))?;
    let exists: Option<String> = sqlx::query_scalar("SELECT id FROM agents WHERE id=?")
        .bind(agent_id)
        .fetch_optional(&agent_store.agent_pool)
        .await
        .map_err(anyhow::Error::from)?;
    if exists.is_none() {
        return Err(bad("Agent not found"));
    }
    let id = id.unwrap_or_else(uuid);
    let privacy = agent_store
        .access_repository()
        .member_access(agent_id)
        .await?
        .conversation_privacy;
    if let Some(expected) = body.get("expected_conversation_privacy") {
        let expected: crate::access::membership::ConversationPrivacy =
            serde_json::from_value(expected.clone())
                .map_err(|_| bad("Invalid privacy expectation"))?;
        if expected != privacy {
            return Err(conflict(
                "Conversation privacy changed; review the notice and retry",
            ));
        }
    }
    app.store
        .record_agent_visit(app.store.current_user_id(), agent_id)
        .await?;
    let value = json!({"conversation_privacy":privacy,"id":id,"agent_id":agent_id,"title":title,"checkpoint_input":[],"checkpoint_through":0,"created_at":now(),
        "auto_naming":{"version":1,"stage":if supplied.is_some() {"locked"} else {"awaiting_message"}}});
    // An auditor chat records its builder chat and audit; the tree nests it and the rows route reads it.
    let mut value = value;
    for field in ["audit_builder_session_id", "audit_id"] {
        let text = body.get(field).and_then(Value::as_str).filter(|text| {
            !text.is_empty()
                && text.len() <= 128
                && text
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        });
        if let Some(text) = text {
            value[field] = json!(text);
        }
    }
    let result = json!({"id":id,"agent_id":agent_id,"title":title});
    let mode = json!({"execution_mode":default_mode(app, agent_id).await?["id"],"revision":0});
    Ok(PreparedSession {
        docs: vec![
            (key("session", &id), value.clone()),
            (key("session_mode", &id), mode),
        ],
        value,
        result,
    })
}
/// A client that already holds this conversation at `history_revision` up to message `since`
/// asks only for what is new; any other revision gets the full transcript.
/// `view=summary` asks only for the session row (title, agent, counts), which is all a client
/// needs to attach to a chat; `view=work` adds the open runs and waiting messages; `view=panels`
/// is what waits for the person; `view=news` is what a closed website chat asks; any other value
/// is refused.
#[derive(Deserialize, Default)]
pub(crate) struct SnapshotArgs {
    pub since: Option<i64>,
    pub history_revision: Option<u64>,
    #[serde(default)]
    pub view: SnapshotView,
    /// The `run_cursor` of the reader's previous answer: with a valid message delta, only the
    /// runs written since are sent ([`snapshot_runs`]).
    pub runs_after: Option<String>,
    /// `tail=1`: without a valid message delta, only the newest [`SNAPSHOT_RECENT`] messages are
    /// sent (not the whole history), and the answer carries `first_seq`, the chat's lowest
    /// sequence, so the reader knows whether older messages exist.
    pub tail: Option<u8>,
    /// An older page: only the newest `limit` (1 to [`SNAPSHOT_RECENT`]) messages below this
    /// sequence, for a reader holding history `history_revision`; nothing else is read.
    pub before: Option<i64>,
    pub limit: Option<i64>,
    /// Comma-separated ids of the run-notice cards (`notice:<run id>`) the reader holds: the
    /// answer's `removed_notices` names those this chat no longer has (at most
    /// [`held_notices::HELD_NOTICES_MAX`] are read; other ids are ignored).
    pub notices: Option<String>,
    /// `line=1`: the reader shows a queued run of theirs; the answer's `line_place` is their place
    /// in the agent's people-at-once line when that line holds it (absent otherwise).
    pub line: Option<u8>,
    /// `looking=<device id, or 1>`: the page is visible, focused, shows this chat and was
    /// touched within three minutes. Push notifications wait or stay quiet for what the reader
    /// sees ([`webagent_notifications::push::presence`]).
    pub looking: Option<String>,
}
/// The newest runs a snapshot carries; a cursor read sends only those written since.
const SNAPSHOT_RUNS: usize = 100;
/// The run projection a reader gets, the last part of a run cursor (it differs between them, and
/// changes for the owner when someone joins): `j` someone who joined, staff included,
/// `s` the owner of a chat others are in, `p` the owner of any other chat.
fn run_view(app: &App, session: &Value) -> &'static str {
    if crate::shared_chat::actor(app) != app.store.current_user_id() {
        "j"
    } else if chat_people::others_involved(session) {
        "s"
    } else {
        "p"
    }
}
/// A run cursor: `<instance>.<clock>.<view>` (see [`run_view`]).
fn run_cursor(instance: &str, clock: i64, view: &str) -> String {
    format!("{instance}.{clock}.{view}")
}
/// The parts of a run cursor: instance, clock and view.
fn parse_run_cursor(token: &str) -> Option<(&str, i64, &str)> {
    let mut parts = token.split('.');
    let (instance, clock, view) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || instance.is_empty() {
        return None;
    }
    let clock = clock.parse::<i64>().ok().filter(|clock| *clock >= 0)?;
    Some((instance, clock, view))
}
/// The snapshot's run part: `(runs, runs_delta, run_cursor, run_window)`. With `after` (the
/// reader's cursor, offered only together with a valid message delta) from this database copy,
/// for the same projection view and not ahead of the clock, only the runs whose view was
/// written since are read, decrypted and projected; `run_window` then lists the newest 100 ids
/// so the reader can rebuild the list and detect a gap. Anything else is the full read, as
/// before, with the clock read first so its cursor never runs ahead of what it sent.
async fn snapshot_runs(
    app: &App,
    id: &str,
    session: &Value,
    after: Option<&str>,
) -> std::result::Result<(Vec<Value>, bool, Option<String>, Option<Vec<String>>), ApiError> {
    let reads_as = run_view(app, session);
    if let Some((instance, clock, view)) = after.and_then(parse_run_cursor) {
        if view == reads_as {
            if let Some(mut changed) = app.store.changed_runs(id, clock).await? {
                if changed.instance == instance && clock <= changed.clock {
                    crate::shared_chat::retain_seen(app, &mut changed.views, "id").await?;
                    let window: Vec<&str> = changed.window.iter().map(String::as_str).collect();
                    if let Some(seen) = crate::shared_chat::seen_runs(app, &window).await? {
                        changed.window.retain(|run| seen.contains(run));
                    }
                    let runs = public_runs(app, changed.views).await?;
                    let cursor = run_cursor(&changed.instance, changed.clock, reads_as);
                    return Ok((runs, true, Some(cursor), Some(changed.window)));
                }
            }
        }
    }
    let clock = app.store.run_clock().await?;
    let mut views = app.store.recent_runs(Some(id)).await?;
    views.truncate(SNAPSHOT_RUNS);
    crate::shared_chat::retain_seen(app, &mut views, "id").await?;
    let runs = public_runs(app, views).await?;
    let cursor = clock.map(|(instance, clock)| run_cursor(&instance, clock, reads_as));
    Ok((runs, false, cursor, None))
}
/// How much of the conversation a snapshot read returns.
#[derive(Deserialize, Default, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub(crate) enum SnapshotView {
    /// Messages, runs, panels and the session row.
    #[default]
    Full,
    /// The session row only; no history is read or decrypted.
    Summary,
    /// The session row, its open runs (`id`, `status`) and its waiting messages (`id`,
    /// `status`, `revision`): what stopping the chat needs, however long the chat is.
    Work,
    /// The session row and what waits for the person: approvals, unanswered cards, the private
    /// panel and, in an outside agent's chat, who asks and its hold after a Stop. No message is read.
    Panels,
    /// The summary, whether the agent is at work, and what happened between the people: what the
    /// closed window of a website's chat asks. No message is read.
    News,
}
/// Run statuses a stop request cancels.
const STOPPABLE_RUNS: [&str; 5] = [
    "queued",
    "running",
    "waiting_approval",
    "paused",
    "waiting_external",
];
/// The chat's waiting messages as this reader sees them (`followup_queue::public`).
pub(crate) async fn reader_queue(app: &App, id: &str) -> anyhow::Result<Value> {
    let mut queue = crate::followup_queue::public(&app.store.followup_queue(id).await?);
    if let Some(entries) = queue["queue"].as_array_mut() {
        crate::shared_chat::retain_seen(app, entries, "id").await?;
    }
    Ok(queue)
}
/// The answer for [`SnapshotView::Work`]. The queue is read before the runs: a message that
/// becomes a run in between is then seen at least once.
async fn open_work(app: &App, id: &str) -> Api {
    let queue = reader_queue(app, id).await?;
    let mut runs = app
        .store
        .session_runs_with_status(id, &STOPPABLE_RUNS)
        .await?;
    crate::shared_chat::retain_seen(app, &mut runs, "id").await?;
    let waiting: Vec<Value> = queue["queue"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| {
            matches!(
                entry["status"].as_str(),
                Some("pending" | "reviewing" | "held")
            )
        })
        .map(
            |entry| json!({"id":entry["id"],"status":entry["status"],"revision":entry["revision"]}),
        )
        .collect();
    let runs: Vec<Value> = runs
        .iter()
        .map(|run| json!({"id":run["id"],"status":run["status"]}))
        .collect();
    Ok(Json(
        json!({"session":crate::shared_chat::session_row(app, id).await?,
        "runs":runs,"queue":waiting}),
    ))
}
/// The answer for [`SnapshotView::News`]. The runs are read before the row, so a run that is no
/// longer among them already has its flag in the row. A run that waits, for an approval too, is
/// still at work: until it ends the row has the flag of the run before it.
async fn open_news(app: &App, id: &str, session: &Value) -> Api {
    let mut runs = app
        .store
        .session_runs_with_status(id, &webagent_engine::repository::STATUS_VIEW_RUNS)
        .await?;
    crate::shared_chat::retain_seen(app, &mut runs, "id").await?;
    let news = super::shared_chat::news(app, id).await?;
    Ok(Json(
        json!({"session":crate::shared_chat::session_row(app, id).await?,
        "others":chat_people::others_involved(session),"working":!runs.is_empty(),"news":news}),
    ))
}
/// The answer for [`SnapshotView::Panels`], each part as the full snapshot has it.
async fn open_panels(app: &App, id: &str, session: &Value) -> Api {
    let mut waiting = app
        .store
        .session_runs_with_status(id, &["waiting_approval"])
        .await?;
    crate::shared_chat::retain_seen(app, &mut waiting, "id").await?;
    let mut components = app.store.base_chat_components(id).await?;
    crate::shared_chat::retain_seen(app, &mut components, "run_id").await?;
    super::panel_answer::mark_answerable(app, session, &mut components).await?;
    components.retain(|row| {
        let card = &row["component"];
        card["authority"] == "user_reply"
            && card["lifecycle"]["user_state"].is_null()
            && card["lifecycle"]["dismissed"] != true
    });
    let mut body = json!({"session":crate::shared_chat::session_row(app, id).await?,
        "access":{"can_control":true},
        "runs":public_runs(app, waiting).await?,"components":components,
        "app_view":tools::core_app_control::projection(app, id).await?});
    if session["outside_agent"].is_object()
        && crate::shared_chat::actor(app) == app.store.current_user_id()
    {
        body["outside"] =
            webagent_outside_agents_host::beside_panels(&app.store, id, session).await?;
    }
    Ok(Json(body))
}
/// Messages a delta snapshot always resends in full, because recent ones can still change
/// in place (admission status, decorations) without a new sequence number.
const SNAPSHOT_RECENT: i64 = 50;
#[cfg(test)]
/// The full conversation snapshot.
pub(crate) async fn snapshot(state: State<App>, path: Path<String>) -> Api {
    snapshot_query(state, path, Query(SnapshotArgs::default())).await
}
pub(crate) async fn snapshot_query(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(args): Query<SnapshotArgs>,
) -> Api {
    // Shared mode (admission-lock R4): the snapshot only reads, so it runs alongside
    // admissions and other snapshots; chat deletion, archive and every other exclusive writer
    // still keep it out. No account stripe: a read needs none.
    // The message cursor is read in the same read transaction as the rows it bounds.
    let _guard = app.gate.shared().await;
    let _session = app
        .store
        .get(&key("session", &id))
        .await?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Session not found".into()))?;
    let looking = args.looking.as_deref().filter(|value| value.len() <= 64);
    if let Some(looking) = looking {
        let device = (looking != "1").then_some(looking);
        webagent_notifications::push::presence::seen(crate::shared_chat::actor(&app), &id, device);
    }
    // The same row the full snapshot carries as "session", after the same session lookup,
    // access guard, without reading the history.
    if args.view == SnapshotView::Summary {
        return Ok(Json(
            // `others`: somebody else is or was in it, so the row's note may be about their request.
            json!({"session":crate::shared_chat::session_row(&app, &id).await?,
                "others":chat_people::others_involved(&_session)}),
        ));
    }
    if args.view == SnapshotView::Work {
        return open_work(&app, &id).await;
    }
    if args.view == SnapshotView::News {
        return open_news(&app, &id, &_session).await;
    }
    if args.view == SnapshotView::Panels {
        return open_panels(&app, &id, &_session).await;
    }
    let history_revision = _session["history_revision"].as_u64().unwrap_or(0);
    // Somebody who joined with the part from joining is sent nothing below it, on any read.
    let part = crate::shared_chat::sees_part(&app);
    let earliest = crate::shared_chat::earliest(&app);
    // An older page: the same session lookup and gate as above, and the same
    // message projection as the full read below, over only the rows below `before`.
    if let Some(before) = args.before {
        if args.history_revision != Some(history_revision) {
            return Err(ApiError(StatusCode::CONFLICT, "History changed".into()));
        }
        let limit = args
            .limit
            .unwrap_or(SNAPSHOT_RECENT)
            .clamp(1, SNAPSHOT_RECENT);
        let (mut messages, mut first_seq) =
            app.store.chat_snapshot_before(&id, before, limit).await?;
        if part {
            messages.retain(|row| row["seq"].as_i64().is_some_and(|seq| seq >= earliest));
            first_seq = app.store.chat_first_seq(&id, earliest).await?;
        }
        public_messages(&app, &_session, &mut messages).await?;
        return Ok(Json(
            json!({"messages":messages,"first_seq":first_seq,"history_revision":history_revision}),
        ));
    }
    let tail = args.tail == Some(1);
    // A reader behind by recorded undos drops its messages from `cut` on and is sent the rest
    // as a delta; any other revision mismatch is the full (or tail) read.
    let cut = args
        .since
        .and(args.history_revision)
        .and_then(|held| webagent_chat::history::history_cut(&_session, held));
    let delta = args
        .since
        .filter(|_| args.history_revision == Some(history_revision))
        .or_else(|| Some(args.since?.min(cut?.saturating_sub(1))));
    let (mut messages, last_seq) = match delta {
        Some(since) => {
            app.store
                .chat_snapshot_since(&id, since.max(earliest - 1), SNAPSHOT_RECENT)
                .await?
        }
        // Past every sequence: only the newest SNAPSHOT_RECENT rows.
        None if tail => {
            app.store
                .chat_snapshot_since(&id, i64::MAX, SNAPSHOT_RECENT)
                .await?
        }
        None if part => {
            app.store
                .chat_snapshot_since(&id, earliest - 1, SNAPSHOT_RECENT)
                .await?
        }
        None => app.store.chat_snapshot(&id).await?,
    };
    if part {
        messages.retain(|row| row["seq"].as_i64().is_some_and(|seq| seq >= earliest));
    }
    let agent_operator = public_messages(&app, &_session, &mut messages).await?;
    let held = crate::shared_chat::held(&app).await?;
    let usage = crate::usage::public(
        &app.store
            .get(&format!("session_usage:{id}"))
            .await?
            .unwrap_or(Value::Null),
    );
    let (runs, runs_delta, run_cursor, run_window) = snapshot_runs(
        &app,
        &id,
        &_session,
        args.runs_after
            .as_deref()
            .filter(|_| delta.is_some() && cut.is_none()),
    )
    .await?;
    let mut components = app.store.base_chat_components(&id).await?;
    crate::shared_chat::retain_seen(&app, &mut components, "run_id").await?;
    super::panel_answer::mark_answerable(&app, &_session, &mut components).await?;
    let mut artifacts = app.store.session_artifacts(&id).await?;
    crate::shared_chat::retain_seen(&app, &mut artifacts, "run_id").await?;
    // Everyone in the chat sees the session task list's progress and the requests it must
    // account for.
    let requests = app.store.task_requests(&id).await?;
    let task_list = match app.store.task_list_current(&id).await? {
        Some(document) => Some(
            json!({"revision":document["revision"],"list":document["list"],
            "requests":crate::api::task_list::request_view(&requests)}),
        ),
        None if !requests.items.is_empty() => Some(json!({"revision":0,"list":null,
            "requests":crate::api::task_list::request_view(&requests)})),
        None => None,
    };
    // The task list and the totals are of the whole chat.
    let task_list = task_list.filter(|_| !part && held.allows(Action::Tasks));
    let usage = if part { Value::Null } else { held.usage(usage) };
    let component_revision = app.store.base_component_revision(&id).await?;
    let app_view = tools::core_app_control::projection(&app, &id).await?;
    let designer_proposal = if part {
        Value::Null
    } else {
        crate::api::designer::projection(&app, &id, &_session).await
    };
    let queue = reader_queue(&app, &id).await?;
    // What this chat painted, and how a repaint is paced: the catch-up path for a live look
    // change (the push is the stream's `config_updated`).
    let agent_id = _session["agent_id"].as_str().unwrap_or("shared_default");
    let look = crate::chat_config::look(&app.store, agent_id).await?;
    let mut body = json!({"access":{"can_send":true,"can_control":true,"can_manage_queue":crate::shared_chat::actor(&app)==app.store.current_user_id(),"agent_operator":agent_operator},"usage":usage,"session":crate::shared_chat::session_row(&app, &id).await?,
        "conversation_privacy":_session["conversation_privacy"],"messages":messages,"runs":runs,"runs_delta":runs_delta,"run_cursor":run_cursor,"run_window":run_window,"components":components,"artifacts":artifacts,"task_list":task_list,"component_revision":component_revision,"look_version":look["version"],"live_update":look["live_update"],"app_view":app_view,"last_seq":last_seq,"delta":delta.is_some(),"queue":queue["queue"],"queue_state":queue["queue_state"],"repeat_similarity":webagent_engine::gates::repeat_similarity()});
    // Only a hidden Designer session with a fresh proposal carries this key, so other snapshots stay as they were.
    if !designer_proposal.is_null() {
        body["designer_proposal"] = designer_proposal;
    }
    // Only a chat an outside agent started carries this key: what it has not read yet, and the
    // request its person ends to let it go on after a Stop.
    if _session["outside_agent"].is_object()
        && crate::shared_chat::actor(&app) == app.store.current_user_id()
    {
        let unread = if webagent_person_requests::messages::direct(&_session) {
            webagent_person_requests::messages::unread(&app.store, &id).await?
        } else {
            Vec::new()
        };
        let held = webagent_outside_agents_host::held_in(&app.store, &id, &_session).await?;
        body["outside"] = json!({"unread":unread,"held":held});
    }
    // Issue reports waiting for this person's Send: the oldest one, how many wait, and the card's
    // access sentence chosen from the chat's own privacy and whether the person asked owns the
    // chat (docs/issue-reporting.md). Absent when none wait.
    let waiting = webagent_issue_reporting::consent::for_requester(
        app.store
            .get(&webagent_issue_reporting::consent::key(&id))
            .await?
            .as_ref(),
        crate::shared_chat::actor(&app),
        webagent_host_core::now() as i64,
    );
    if let Some(first) = waiting.first() {
        let owner = crate::shared_chat::actor(&app) == app.store.current_user_id();
        let privacy = _session["conversation_privacy"]
            .as_str()
            .unwrap_or("private");
        // A guest's report carries no name: the card says so (a role that can't be read says
        // the account line, as before).
        let guest = crate::shared_chat::live_access(
            &app.store,
            crate::shared_chat::actor(&app),
            &id,
            agent_id,
        )
        .await
        .is_ok_and(|access| access.principal.role == webagent_access::Role::Guest);
        body["issue_reports"] = json!({"items": [first], "count": waiting.len(),
            "access": webagent_issue_reporting::consent::access_sentence(privacy, owner),
            "sent_as": webagent_issue_reporting::consent::sent_as_sentence(guest)});
    }
    // Only a tail reader is told where the history starts; every other answer is unchanged.
    if tail {
        body["first_seq"] = json!(app.store.chat_first_seq(&id, earliest).await?);
    }
    if let Some(cut) = cut {
        body["history_cut"] = json!(cut);
    }
    // PEOPLE-LINE: a reader showing a queued run asks (`line=1`) and is told their own place in
    // the agent's people-at-once line (a count only, of their own slot; never who else waits).
    // Decoration only: a failed lookup is logged and leaves the place out, never the read.
    if args.line == Some(1) {
        match app
            .store
            .people_line_place(&id, crate::shared_chat::actor(&app))
            .await
        {
            Ok(Some(place)) => body["line_place"] = json!(place),
            Ok(None) => {}
            Err(error) => tracing::warn!(%error, session = %id, "People line place not read"),
        }
    }
    // A notice is deleted without a message announcing it (a run resumed, a loop serves again):
    // a reader that names the cards it holds learns which are gone. Without held notice ids the
    // answer is unchanged.
    let held = held_notices::held_notice_ids(args.notices.as_deref().unwrap_or_default());
    if !held.is_empty() {
        body["removed_notices"] = json!(app.store.chat_missing_notices(&id, &held).await?);
    }
    Ok(Json(body))
}

/// The per-caller message projection every chat read applies (full, delta, tail and older
/// page): attachment links, shared-chat authorship, manager and context-remedy decorations,
/// and notice causes kept for agent operators and installation administrators only. Returns
/// whether the caller is an agent operator.
async fn public_messages(
    app: &App,
    session: &Value,
    messages: &mut [Value],
) -> std::result::Result<bool, ApiError> {
    let agent = session["agent_id"].as_str().unwrap_or("shared_default");
    Ok(reader_messages(app, crate::shared_chat::actor(app), agent, messages).await?)
}
/// The one projection of chat rows for a reader: the chat reads above and the live event
/// stream both call it, so they cannot differ. Attaches files, the shared-chat projection,
/// manager labels and context-fix decisions, then drops each notice's full cause
/// (`content.detail`) unless `reader` is the agent's operator or an installation
/// administrator. Reads the reader's authority fresh on every call. Returns whether the
/// reader operates the agent.
pub(crate) async fn reader_messages(
    app: &App,
    reader: &str,
    agent: &str,
    messages: &mut [Value],
) -> anyhow::Result<bool> {
    uploads::message_files(app, messages).await?;
    crate::shared_projection::messages(app, messages).await?;
    crate::manager::decorate(app, messages).await?;
    crate::api::context_remedy::decorate(app, messages).await?;
    // Agent operators decide fixes such as raising the compaction trigger after a context error.
    let rights = app.store.agent_authority(reader, agent).await.ok();
    let agent_operator = rights
        .as_ref()
        .is_some_and(|rights| rights["can_manage"] == true);
    // A notice's full cause is for agent operators and installation administrators only.
    let installation_admin = rights
        .as_ref()
        .is_some_and(|rights| rights["installation_administrator"] == true);
    if !agent_operator && !installation_admin {
        drop_notice_details(messages);
        // That no review model answered is for those who manage the agent, not for its visitors.
        for item in messages.iter_mut().filter_map(Value::as_object_mut) {
            item.remove("not_reviewed");
        }
    }
    let owner = rights
        .as_ref()
        .and_then(|rights| rights["owner_id"].as_str());
    refusals(app, reader, agent, owner, messages).await?;
    Ok(agent_operator)
}
/// Finishes the notices of runs the owner's catalog switch refused, which are stored with the
/// neutral text: `waits` while the run continues by itself, for every reader, with `can_stop` for
/// the chat's owner and whoever asked for the run (as the cancel route allows), and for the one
/// who pays for the run the sentence that says why, with `add_credit` when it offers that.
async fn refusals(
    app: &App,
    reader: &str,
    agent: &str,
    owner: Option<&str>,
    messages: &mut [Value],
) -> anyhow::Result<()> {
    use webagent_models::catalog_switch::{offers_credit, READER_TEXT};
    for item in messages.iter_mut().filter(|item| item["role"] == "notice") {
        if item["content"]["error"] != READER_TEXT {
            continue;
        }
        let id = item["run_id"].as_str().unwrap_or_default();
        let Some(run) = app.store.get(&key("run", id)).await? else {
            continue;
        };
        if webagent_engine::balance_wait::continues(&run, now()) {
            item["content"]["waits"] = json!(true);
            let own = app.store.current_user_id();
            if reader == own || run["requester_user_id"] == reader {
                item["content"]["can_stop"] = json!(true);
            }
        }
        let agent = run["agent_id"].as_str().unwrap_or(agent);
        let requester = run["requester_user_id"].as_str();
        let payer = webagent_access::billing_link::payer(agent, owner.unwrap_or(""), requester);
        if payer == Some(reader) {
            let text = crate::shared_projection::payer_sentence(app, &run, reader).await?;
            item["content"]["error"] = json!(text);
            if offers_credit(text) {
                item["content"]["add_credit"] = json!(true);
            }
        }
    }
    Ok(())
}
/// Removes each notice's operator-only full cause (`content.detail`). Every reader of chat
/// rows that does not check the reader's authority, such as state inspection (which also
/// feeds the agent's state_inspect tool), drops it unconditionally.
pub(crate) fn drop_notice_details(messages: &mut [Value]) {
    for item in messages.iter_mut().filter(|item| item["role"] == "notice") {
        if let Some(content) = item["content"].as_object_mut() {
            content.remove("detail");
        }
    }
}
/// Characters of a first message returned for the Spawns panel preview.
const FIRST_MESSAGE_PREVIEW: usize = 600;

/// A session's first user message, trimmed for a preview: for a spawned sub-agent, the
/// prompt it was started with. Everybody in the chat reads it, from their own part of the chat.
pub(crate) async fn first_message(State(app): State<App>, Path(id): Path<String>) -> Api {
    app.store
        .get(&key("session", &id))
        .await?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Session not found".into()))?;
    let first = app
        .store
        .first_user_message(&id, crate::shared_chat::earliest(&app))
        .await?;
    let text = first.as_ref().map(|(content, _)| {
        let text = content
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| content.to_string());
        text.chars().take(FIRST_MESSAGE_PREVIEW).collect::<String>()
    });
    Ok(Json(
        json!({"text": text, "created_at": first.map(|(_, at)| at)}),
    ))
}
/// Levels walked up to the root and down from it in one tree read.
pub(crate) const TREE_MAX_DEPTH: usize = 16;
/// Sessions one tree read returns, the root included.
pub(crate) const TREE_MAX_MEMBERS: usize = 100;
/// The open session's sub-agent family for the More shelf, as public session rows: its root
/// (the furthest active ancestor of the same agent) and the root's active descendants (see
/// [`tree_members`]). Only the chat's owner gets rows, from the owner's own sessions; a
/// participant, staff or the embedded widget gets none. Relations come from the stored
/// session facts, so only the rows returned are decrypted.
pub(crate) async fn session_tree_api(
    State(app): State<App>,
    Path(id): Path<String>,
    embedded: bool,
) -> Api {
    let session = app
        .store
        .get(&key("session", &id))
        .await?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Session not found".into()))?;
    let owner = app
        .chat_access
        .as_ref()
        .is_some_and(|access| access.is_owner());
    if !owner || embedded {
        return Ok(Json(json!({"sessions": []})));
    }
    let agent = session["agent_id"].as_str().unwrap_or("shared_default");
    // (id, parent) of every active, listed session of this agent, as the active list has them.
    let nodes: Vec<(String, Option<String>)> = match app.store.session_facts().await {
        Some(facts) => facts
            .into_iter()
            .filter(|fact| {
                fact.status.as_deref() == Some("active")
                    && !fact.has(webagent_storage::revisions::UNLISTED)
                    && fact.agent_id.as_deref().unwrap_or("shared_default") == agent
            })
            .map(|fact| (fact.id, fact.parent_id))
            .collect(),
        // Facts unreadable: the listed sessions, decrypted as the list read does.
        None => app
            .store
            .ordered_sessions()
            .await?
            .into_iter()
            .filter(|row| row["agent_id"].as_str().unwrap_or("shared_default") == agent)
            .filter_map(|row| {
                let id = row["id"].as_str()?.to_owned();
                let parent = row["parent_session_id"]
                    .as_str()
                    .or(row["audit_builder_session_id"].as_str());
                Some((id, parent.map(str::to_owned)))
            })
            .collect(),
    };
    // Only listed sessions come back: an archived or module-silent open chat is not its own
    // row (as with the active list), though its active children are.
    let listed: std::collections::HashSet<&str> =
        nodes.iter().map(|(node, _)| node.as_str()).collect();
    let mut rows = Vec::new();
    for member in tree_members(&id, &nodes) {
        if !listed.contains(member.as_str()) {
            continue;
        }
        if let Ok(row) = app.store.session_read_summary(&member).await {
            rows.push(row);
        }
    }
    Ok(Json(json!({"sessions": rows})))
}
/// The ids of `id`'s family among `nodes` ((id, parent) pairs): the root first, then its
/// descendants breadth first in id order. At most [`TREE_MAX_DEPTH`] levels each way and
/// [`TREE_MAX_MEMBERS`] ids; a parent outside `nodes` ends the walk up, and a cycle stops both.
pub(crate) fn tree_members(id: &str, nodes: &[(String, Option<String>)]) -> Vec<String> {
    use std::collections::{HashMap, HashSet, VecDeque};
    let known: HashSet<&str> = nodes.iter().map(|(node, _)| node.as_str()).collect();
    let parent_of: HashMap<&str, &str> = nodes
        .iter()
        .filter_map(|(node, parent)| Some((node.as_str(), parent.as_deref()?)))
        .collect();
    let mut root = id;
    let mut above = HashSet::from([id]);
    for _ in 0..TREE_MAX_DEPTH {
        match parent_of.get(root) {
            Some(&parent) if known.contains(parent) && above.insert(parent) => root = parent,
            _ => break,
        }
    }
    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    for (child, parent) in nodes {
        if let Some(parent) = parent.as_deref() {
            children.entry(parent).or_default().push(child.as_str());
        }
    }
    for list in children.values_mut() {
        list.sort_unstable();
    }
    let mut family = vec![root.to_owned()];
    let mut placed = HashSet::from([root]);
    let mut queue = VecDeque::from([(root, 0_usize)]);
    while let Some((at, depth)) = queue.pop_front() {
        if depth >= TREE_MAX_DEPTH {
            continue;
        }
        for &child in children.get(at).map(Vec::as_slice).unwrap_or_default() {
            if family.len() >= TREE_MAX_MEMBERS {
                return family;
            }
            if placed.insert(child) {
                family.push(child.to_owned());
                queue.push_back((child, depth + 1));
            }
        }
    }
    family
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SessionModeBody {
    pub(crate) mode: String,
    #[serde(default)]
    pub(crate) expected_revision: Option<u64>,
    #[serde(default)]
    pub(crate) confirm_write: bool,
}
/// Opening a session in the app: an experimental keep-alive may ping it once before its
/// cache times out. Recorded only for sessions keep-alive is following. The marker is a write
/// to the owner's store, so only somebody in the chat may set it.
pub(crate) async fn session_visit(State(app): State<App>, Path(id): Path<String>) -> Api {
    if app.store.get(&key("session", &id)).await?.is_none() {
        return Err(ApiError(StatusCode::NOT_FOUND, "Session not found".into()));
    }
    let followed = app
        .store
        .get(&format!("keep_alive:{id}"))
        .await?
        .is_some_and(|timing| timing["stopped"] != true);
    if followed {
        app.store
            .put(
                &format!("keep_alive_visit:{id}"),
                &json!({"session_id":id,"at":now()}),
            )
            .await?;
    }
    Ok(Json(json!({"recorded":followed})))
}
/// The execution mode a new chat with this agent starts in.
pub(crate) async fn default_mode(
    app: &App,
    agent_id: &str,
) -> std::result::Result<Value, ApiError> {
    let config = crate::agents_api::modes_config(&app.store, agent_id).await?;
    let default = crate::chat_config::new_chat_mode(
        &app.store,
        &app.chat_preferences_path,
        agent_id,
        &config,
    )
    .await?;
    webagent_agents::modes::resolve(&config, &default)
        .map(|entry| json!({"id": entry["id"]}))
        .map_err(|_| bad("Unknown chat default execution mode"))
}
/// Whether a person drives this chat. A sub-agent's or an auditor's model and mode were chosen by
/// the agent or the broker, so a person's controls say nothing about them.
pub(crate) fn persons_chat(session: &Value) -> bool {
    session["parent_session_id"]
        .as_str()
        .is_none_or(str::is_empty)
        && !session["audit_id"].is_string()
        && !session["audit_builder_session_id"].is_string()
}
pub(crate) async fn session_mode_get(State(app): State<App>, Path(id): Path<String>) -> Api {
    if app.store.get(&key("session", &id)).await?.is_none() {
        return Err(ApiError(StatusCode::NOT_FOUND, "Session not found".into()));
    }
    let mode = session_mode(&app, &id).await?;
    // The mode's own instructions are for people who may choose it.
    if !crate::shared_chat::held(&app).await?.allows(Action::Mode) {
        return Ok(Json(
            json!({"execution_mode":mode["execution_mode"],"revision":mode["revision"]}),
        ));
    }
    Ok(Json(mode))
}
pub(crate) async fn session_mode_set(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(body): Json<SessionModeBody>,
) -> Api {
    // A person's own change, in any chat; the check below covers the agent's tool.
    let agent = session_agent_id(&app, &id).await?;
    // Another person's mode is their own choice, so theirs is checked for the default as well.
    if crate::shared_chat::actor(&app) != app.store.current_user_id()
        || json!(body.mode) != default_mode(&app, &agent).await?["id"]
    {
        crate::chat_config::require(&app, Action::Mode).await?;
    }
    change_session_mode_authorized(
        &app,
        &id,
        &body.mode,
        body.expected_revision,
        None,
        body.confirm_write,
    )
    .await
}
/// The person's choice of browser for this chat: `server`, `own`, or `agent` (let the agent
/// choose again, which removes the choice); `page` or `own` brings a run that went on in the
/// server browser back to the app's or the person's own, whichever the agent's setting names.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ChatBrowserBody {
    pub(crate) browser: String,
}

/// Choose which browser this chat's Browser Control calls use, under the agent's `both` setting
/// (`access::browser_choice`). Anyone who may write in the chat and holds the Browser control
/// (`Action::Browser`) may choose; their choice
/// outranks the agent's (`browser_status use` is refused until they pick `agent`). A call decided
/// for the other browser no longer runs (`browser_choice::record`).
pub(crate) async fn session_browser_set(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(body): Json<ChatBrowserBody>,
) -> Api {
    use webagent_access::browser_choice as choice;
    let _guard = app.gate.lock().await;
    // The same admission as writing in the chat, then the Browser control for this person's
    // level; a joined person who sees only a part of the chat may not switch it.
    crate::shared_chat::active_session(&app.store, &id).await?;
    if crate::shared_chat::sees_part(&app) {
        return Err(crate::chat_config::refused(Action::Browser));
    }
    crate::chat_config::require(&app, Action::Browser).await?;
    let visibility = crate::session_agent_abilities(&app, &id).await?;
    if !choice::reads_chat_record(&visibility) {
        return Err(bad(
            "This agent uses one browser only; its owner chooses it in Browser Control's settings",
        ));
    }
    let key = format!("{}{id}", choice::CHAT_RECORD);
    let home = choice::home(&visibility);
    match (home, body.browser.as_str()) {
        (Some(home), asked) if asked == choice::label(home) => {
            // Only a run that went on elsewhere comes back; it hears so at its next call.
            let back = |record: Option<Value>| {
                let record = record.map(|record| match choice::away_run(&record) {
                    Some(run) => choice::back_record(run, home, now()),
                    None => record,
                });
                (record, ())
            };
            app.store.update(&key, back).await?;
        }
        (Some(choice::Browser::Own), _) => {
            return Err(bad(
                "browser must be own: this agent works in the person's own browser",
            ))
        }
        (Some(_), _) => {
            return Err(bad(
                "browser must be page: this agent works in the app's browser",
            ))
        }
        (None, "agent") => app.store.delete(&key).await?,
        (None, browser @ ("server" | "own")) => {
            app.store
                .put(
                    &key,
                    &json!({"browser":browser,"set_by":"person",
                        "by":crate::shared_chat::actor(&app),"at":now()}),
                )
                .await?;
        }
        (None, _) => return Err(bad("browser must be server, own or agent")),
    }
    Ok(Json(json!({"browser":body.browser})))
}

#[derive(Clone, Copy)]
pub(crate) struct ModeCall<'a> {
    pub run_id: &'a str,
    pub generation: &'a str,
    pub pending_id: &'a str,
}

pub(crate) async fn change_session_mode(
    app: &App,
    id: &str,
    mode: &str,
    expected_revision: Option<u64>,
    tool: Option<ModeCall<'_>>,
) -> Api {
    change_session_mode_authorized(app, id, mode, expected_revision, tool, true).await
}
async fn change_session_mode_authorized(
    app: &App,
    id: &str,
    mode: &str,
    expected_revision: Option<u64>,
    tool: Option<ModeCall<'_>>,
    human_confirmed: bool,
) -> Api {
    let guard = app.gate.lock().await;
    if app.store.get(&key("session", &id)).await?.is_none() {
        return Err(ApiError(StatusCode::NOT_FOUND, "Session not found".into()));
    }
    let owner = app.store.current_user_id();
    let person = crate::shared_chat::actor(app);
    let own = person == owner;
    let current = session_mode(&app, &id).await?;
    // What was chosen: while others are in the chat a chosen Auto works as Ask.
    let stored = if current["chosen_mode"].is_string() {
        &current["chosen_mode"]
    } else {
        &current["execution_mode"]
    };
    let agent = session_agent_id(app, id).await?;
    let config = crate::agents_api::modes_config(&app.store, &agent).await?;
    let named = webagent_agents::modes::resolve(&config, mode)
        .map_err(|_| bad("Unknown execution mode"))?;
    // Without the Mode control only the agent's own default is left, whoever asks: the person,
    // or the agent's tool on their approval. Sub-agent and audit chats are the agent's.
    let session = app
        .store
        .get(&key("session", id))
        .await?
        .unwrap_or_default();
    if persons_chat(&session)
        && (!own || named["id"] != default_mode(app, &agent).await?["id"])
        && !crate::chat_config::held_by(app, id, &agent)
            .await?
            .allows(Action::Mode)
    {
        return Err(crate::chat_config::refused(Action::Mode));
    }
    if named["id"] == "auto" && !own {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Only the chat owner can use Auto".into(),
        ));
    }
    if named["id"] == "auto" && current["shared"] == true {
        return Err(conflict("Auto is off while other people are in this chat"));
    }
    // Entering Auto skips approvals, so it crosses a human checkpoint unless the
    // agent's effective chat-preferences.json waives the browser confirmation. Revision fencing
    // and model-call authorization remain mandatory.
    let entering_auto = named["id"] == "auto" && stored != "auto";
    if tool.is_none()
        && entering_auto
        && (expected_revision.is_none()
            || (crate::chat_config::preferences(app, &agent)
                .await?
                .confirm_auto_mode
                && !human_confirmed))
    {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Confirm Auto mode with the current revision".into(),
        ));
    }
    let receipt = tool.map(|call| {
        let key = format!("receipt:session_mode:{id}:{}", call.pending_id);
        let hash = digest(&json!([
            id,
            mode,
            expected_revision,
            call.run_id,
            call.generation,
            call.pending_id
        ]));
        (key, hash)
    });
    if let Some((receipt_key, hash)) = &receipt {
        if let Some(saved) = app.store.get(receipt_key).await? {
            if saved["request_hash"] != *hash {
                return Err(conflict("Mode call receipt mismatch"));
            }
            return Ok(Json(saved["result"].clone()));
        }
    }
    if let Some(call) = tool {
        if expected_revision.is_none()
            || uuid::Uuid::parse_str(call.run_id).is_err()
            || uuid::Uuid::parse_str(call.pending_id).is_err()
            || call.generation.is_empty()
        {
            return Err(bad("Invalid mode call identity or revision"));
        }
        let agent = session_agent_id(app, id).await?;
        let run = app.run(call.run_id).await?;
        let (mode_revision, visibility, state) = ability_controls(app, id).await?;
        let access =
            crate::shared_chat::live_access(&app.store, crate::shared_chat::actor(app), id, &agent)
                .await?;
        if run["session_id"] != id
            || run["agent_id"] != agent
            || run["generation"] != call.generation
            || run["status"] != "running"
            || run["phase"] != "tools"
            || run["pending"]["id"] != call.pending_id
            || run["pending"]["name"] != "set_execution_mode"
            || run["pending"]["state"] != "executing"
            || run["pending"]["mode_revision"] != json!(mode_revision)
            || run["pending"]["visibility_revision"] != visibility["revision"]
            || run["pending"]["ability_state_revision"] != state["revision"]
            || run["pending"]["access_revision"] != json!(access.revision.clone())
            || !access.admitted()
            || live_tool_decision(
                app,
                &access,
                "set_execution_mode",
                &visibility,
                &state,
                &run["loaded_abilities"],
            )
            .permission
                == access::Permission::Off
        {
            return Err(conflict("Mode call authorization changed"));
        }
        if entering_auto && run["pending"]["human_approved"] != true {
            return Err(ApiError(
                StatusCode::FORBIDDEN,
                "Auto mode requires approval".into(),
            ));
        }
    }
    if expected_revision.is_some_and(|revision| current["revision"].as_u64() != Some(revision)) {
        return Err(conflict("Session mode revision changed"));
    }
    let next =
        json!({"execution_mode":named["id"],"revision":current["revision"].as_u64().unwrap()+1});
    let mode_key = key("session_mode", &id);
    let record = app.store.get(&mode_key).await?;
    let mut docs = vec![(
        mode_key,
        chat_people::choices_put(
            record.as_ref(),
            default_session_mode(),
            owner,
            person,
            next.clone(),
        ),
    )];
    // The model follows the mode: a switch drops the chat's own model pick, so the
    // new mode's text model applies from the next model call.
    let controls_key = format!("session_chat_controls:{id}");
    if named["id"] != *stored {
        let record = app.store.get(&controls_key).await?;
        let saved = record
            .as_ref()
            .and_then(|record| chat_people::choices_of(record, owner, person));
        if let Some(saved) = saved.filter(|saved| !saved["entry_id"].is_null()) {
            let revision = saved["revision"].as_u64().unwrap_or(0) + 1;
            docs.push((
                controls_key,
                chat_people::choices_put(
                    record.as_ref(),
                    json!({"entry_id":null,"revision":0}),
                    owner,
                    person,
                    json!({"entry_id":null,"effort":null,"revision":revision}),
                ),
            ));
        }
    }
    if let Some((receipt_key, hash)) = receipt {
        docs.push((receipt_key, json!({"request_hash":hash,"result":next})));
    }

    for view in app.store.active_runs_for(id).await? {
        if view["session_id"] != id || view["status"] != "waiting_approval" {
            continue;
        }
        let mut run = app.run(view["id"].as_str().unwrap()).await?;
        // The mode is this person's: another person's waiting call keeps its question.
        if run["requester_user_id"].as_str().unwrap_or(owner) != person {
            continue;
        }
        run["pending"]["state"] = json!("requested");
        run["pending"]["decision"] = Value::Null;
        run["status"] = json!("queued");
        run["updated_at"] = json!(now());
        docs.push((key("run", run["id"].as_str().unwrap()), run));
    }
    app.store
        .atomic_docs_event(
            docs,
            &id,
            "session_mode_changed",
            &shared_payload(own, &next),
        )
        .await?;
    // Closing the chat's resources can wait for the tool worker (#644).
    drop(guard);
    // A mode change keeps admitted builds: the lease watcher revokes one only if its
    // build permission or deploy gate actually changed.
    // They are the chat's, so only its owner's change closes them.
    if own {
        phase3_api::stop_session_resources(&app, &id, true).await?;
    }
    Ok(Json(next))
}
/// The event of a person's change of their own mode, model or abilities. Everyone in the chat
/// reads events, so another person's says only that something changed.
pub(crate) fn shared_payload(own: bool, choice: &Value) -> Value {
    if own {
        choice.clone()
    } else {
        json!({"revision":choice["revision"]})
    }
}
pub(crate) async fn archive_session_api(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(body): Json<crate::store::session::SessionLifecycle>,
) -> Api {
    lifecycle_session_api(app, id, body, false).await
}
/// Sub agent sessions of `sid` that are not deleted.
async fn spawn_children(app: &App, sid: &str) -> Result<Vec<Value>, ApiError> {
    Ok(app.store.spawn_child_sessions(sid).await?)
}
/// A short request ID for the cascade step on `child` caused by request `request`.
fn cascade_request(request: &str, child: &str) -> String {
    format!("cascade-{}", &digest(&json!([request, child]))[..32])
}
/// Archive sub agents with their parent, recursively. Separate sessions it started keep
/// running. A child that cannot be archived now is left for the user.
async fn archive_children(app: &App, sid: &str, request: &str) -> Result<(), ApiError> {
    for child in spawn_children(app, sid).await? {
        let Some(id) = child["id"].as_str().filter(|_| child["status"] == "active") else {
            continue;
        };
        let body = crate::store::session::SessionLifecycle {
            client_request_id: cascade_request(request, id),
            expected_revision: child["metadata_revision"].as_u64().unwrap_or(0),
        };
        if Box::pin(lifecycle_session_api(
            app.clone(),
            id.to_owned(),
            body,
            false,
        ))
        .await
        .is_err()
        {
            tracing::warn!("Sub agent archive deferred");
        }
    }
    Ok(())
}
pub(crate) async fn delete_session_api(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(body): Json<crate::store::session::SessionLifecycle>,
) -> Api {
    let request = body.client_request_id.clone();
    // Automations go first: the service refuses a call scoped to a deleted session.
    if app
        .store
        .get(&key("session", &id))
        .await?
        .is_some_and(|s| s["status"] == "archived")
    {
        crate::modules::cancel_session_automations(&app, &id).await?;
    }
    let deleted = delete_one(app.clone(), id.clone(), body).await?;
    // Sub agents go with their parent: archive any still active, then delete each.
    archive_children(&app, &id, &request).await?;
    for child in spawn_children(&app, &id).await? {
        let Some(child_id) = child["id"]
            .as_str()
            .filter(|_| child["status"] == "archived")
        else {
            continue;
        };
        let child_body = crate::store::session::SessionLifecycle {
            client_request_id: cascade_request(&request, child_id),
            expected_revision: child["metadata_revision"].as_u64().unwrap_or(0),
        };
        if Box::pin(delete_session_api(
            State(app.clone()),
            Path(child_id.to_owned()),
            Json(child_body),
        ))
        .await
        .is_err()
        {
            tracing::warn!("Sub agent deletion deferred");
        }
    }
    Ok(deleted)
}
async fn delete_one(app: App, id: String, body: crate::store::session::SessionLifecycle) -> Api {
    use crate::store::session::SessionPatchOutcome;
    let validation = crate::store::session::SessionPatch {
        client_request_id: body.client_request_id.clone(),
        expected_revision: body.expected_revision,
        title: None,
        pinned: Some(false),
        settled: None,
        flag_dismissed: None,
        flag_run_id: None,
    };
    validation.validate().map_err(bad)?;
    if let Some(session) = app
        .store
        .get(&key("session", &id))
        .await?
        .filter(|s| s["status"] == "archived")
    {
        if session["metadata_revision"].as_u64() != Some(body.expected_revision) {
            return Err(conflict("Session metadata revision changed"));
        }
        crate::api::voice::drop_dictation(&app, &id).await;
        crate::phase3_api::stop_session_runs(&app, &id).await?;
        // The slow part of finding the chat's records, before the gate.
        app.store.record_missing_owners().await?;
    }
    // The gate is held only for the deletion, which checks again that the chat is archived and
    // unchanged: what surrounds it can wait seconds for the tool worker (#644).
    let deleted = {
        let _guard = app.gate.lock().await;
        app.store.delete_session(&id, &body).await?
    };
    match deleted {
        SessionPatchOutcome::Saved(value) => {
            crate::phase3_api::purge_browser_folder(&app, &id).await;
            // They can hold addresses, and stand outside the chat owner's own database.
            for document in webagent_access::browser_choice::chat_documents(&id) {
                if app.store.delete(&document).await.is_err() {
                    tracing::warn!("A deleted chat's browser record was not removed");
                }
            }
            Ok(Json(value))
        }
        SessionPatchOutcome::NotFound => {
            Err(ApiError(StatusCode::NOT_FOUND, "Session not found".into()))
        }
        SessionPatchOutcome::Conflict(message) => Err(conflict(message)),
        SessionPatchOutcome::Invalid(message) => Err(bad(message)),
    }
}
pub(crate) async fn unarchive_session_api(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(body): Json<crate::store::session::SessionLifecycle>,
) -> Api {
    lifecycle_session_api(app, id, body, true).await
}
async fn lifecycle_session_api(
    app: App,
    id: String,
    body: crate::store::session::SessionLifecycle,
    unarchive: bool,
) -> Api {
    use crate::store::session::SessionPatchOutcome;
    let guard = app.gate.lock().await;
    match app.store.lifecycle_session(&id, &body, unarchive).await? {
        SessionPatchOutcome::Saved(value) => {
            if !unarchive
                && app
                    .store
                    .get(&key("session", &id))
                    .await?
                    .is_some_and(|s| s["status"] == "archived")
            {
                crate::api::voice::drop_dictation(&app, &id).await;
                // Run cancels take the gate; archive then stops sub-agents, automations and resources.
                drop(guard);
                crate::api::session_stop::stop_session_work(&app, &id, "archive", false).await?;
                archive_children(&app, &id, &body.client_request_id).await?;
            }
            Ok(Json(value))
        }
        SessionPatchOutcome::NotFound => {
            Err(ApiError(StatusCode::NOT_FOUND, "Session not found".into()))
        }
        SessionPatchOutcome::Conflict(message) => Err(conflict(message)),
        SessionPatchOutcome::Invalid(message) => Err(bad(message)),
    }
}

#[cfg(test)]
mod session_list_page_tests {
    use super::*;
    /// #644: deleting a chat whose resources a stuck tool worker keeps open leaves the app-wide
    /// gate free for every other write.
    #[tokio::test]
    async fn deleting_a_chat_frees_the_gate_while_a_worker_is_stuck() {
        let wait = std::time::Duration::from_secs;
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::uuid();
        app.store
            .put(
                &key("session", &sid),
                &json!({"id":sid,"agent_id":"shared_default","status":"archived","metadata_revision":1}),
            )
            .await
            .unwrap();
        // Takes the call and never answers it.
        let worker = tokio::net::UnixListener::bind(&app.tool_socket).unwrap();
        let deleting = tokio::spawn(delete_one(
            app.clone(),
            sid.clone(),
            crate::store::session::SessionLifecycle {
                client_request_id: "stuck-delete".into(),
                expected_revision: 1,
            },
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
        // The worker did not confirm, so the archived chat stays for another try.
        assert!(tokio::time::timeout(wait(60), deleting)
            .await
            .expect("the deletion ends")
            .unwrap()
            .is_err());
        let kept = app.store.get(&key("session", &sid)).await.unwrap().unwrap();
        assert_eq!(kept["status"], "archived");
    }
    // The shelf's reading: every group's count, rows only for the groups asked for, page by page,
    // and the change of a whole group from its heading's menu.
    #[tokio::test]
    async fn session_groups_count_all_and_list_only_what_is_asked() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let mut ids = Vec::new();
        for (settled, status) in [
            (false, "active"),
            (false, "active"),
            (true, "active"),
            (false, "archived"),
        ] {
            let sid = crate::runtime_tests::conversation(&app).await;
            crate::runtime_tests::queued(&app, &sid).await;
            sqlx::query("DELETE FROM run_index WHERE session_id=?")
                .bind(&sid)
                .execute(&app.store.pool)
                .await
                .unwrap();
            let mut doc = app.store.get(&key("session", &sid)).await.unwrap().unwrap();
            doc["settled"] = json!(settled);
            doc["status"] = json!(status);
            app.store.put(&key("session", &sid), &doc).await.unwrap();
            ids.push(sid);
        }
        let read = |groups: &str, offset, without: Option<&str>| {
            sessions(
                State(app.clone()),
                Query(SessionListArgs {
                    groups: Some(groups.into()),
                    limit: Some(1),
                    offset,
                    without: without.map(str::to_owned),
                    ..Default::default()
                }),
            )
        };
        let first = read("open", None, None).await.unwrap().0;
        let count = |page: &Value, group: &str| page["groups"][group]["count"].as_u64().unwrap();
        assert_eq!(count(&first, "open"), 2);
        assert_eq!(count(&first, "settled"), 1);
        assert_eq!(count(&first, "archived"), 1);
        assert_eq!(count(&first, "list"), 2 + count(&first, "main"));
        assert_eq!(first["groups"]["open"]["next_offset"], 1);
        assert!(first["groups"]["settled"]["sessions"].is_null());
        let second = read("open,settled", Some(1), None).await.unwrap().0;
        assert!(second["groups"]["open"]["next_offset"].is_null());
        let shown = |page: &Value| page["groups"]["open"]["sessions"][0]["id"].clone();
        assert_ne!(shown(&first), shown(&second));
        // A change of one record shows at once, though the others' rows were kept.
        let mut doc = app
            .store
            .get(&key("session", &ids[0]))
            .await
            .unwrap()
            .unwrap();
        doc["settled"] = json!(true);
        app.store.put(&key("session", &ids[0]), &doc).await.unwrap();
        let after = read("open", None, None).await.unwrap().0;
        assert_eq!((count(&after, "open"), count(&after, "settled")), (1, 2));
        assert_eq!(shown(&after), json!(ids[1]));
        let none = read("open", None, Some("shared_default")).await.unwrap().0;
        assert_eq!((count(&none, "open"), count(&none, "archived")), (0, 0));
        assert_eq!(
            read("nonsense", None, None).await.unwrap_err().0,
            StatusCode::BAD_REQUEST
        );
        let change = |action, group: &str, skip: Vec<String>| GroupChange {
            action,
            group: group.into(),
            agent: None,
            without: Vec::new(),
            skip,
        };
        let targets = group_targets(&app, &change(GroupAction::Archive, "settled", vec![]))
            .await
            .unwrap();
        assert_eq!(targets.len(), 2);
        let left = group_targets(
            &app,
            &change(GroupAction::Archive, "settled", vec![ids[0].clone()]),
        )
        .await
        .unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].0, ids[2]);
        assert!(
            group_targets(&app, &change(GroupAction::Settle, "main", vec![]))
                .await
                .is_err()
        );
    }
    // Pages follow Main Chat, then pins, then the newest activity; the agent filter and run
    // status come from the batched reads.
    #[tokio::test]
    async fn session_list_pages_in_main_chat_pin_activity_order() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let mut ids = Vec::new();
        // A saved record never lowers its activity time, so the order is checked by the
        // rows' own times; the pin is what this test sets.
        for pinned in [true, false, false] {
            let sid = crate::runtime_tests::conversation(&app).await;
            crate::runtime_tests::queued(&app, &sid).await;
            let mut doc = app.store.get(&key("session", &sid)).await.unwrap().unwrap();
            doc["pinned"] = json!(pinned);
            app.store.put(&key("session", &sid), &doc).await.unwrap();
            ids.push(sid);
        }
        let page = |limit, offset, agent: Option<&str>| {
            sessions(
                State(app.clone()),
                Query(SessionListArgs {
                    status: None,
                    limit,
                    offset,
                    agent: agent.map(str::to_owned),
                    profile: None,
                    ..Default::default()
                }),
            )
        };
        let ids_of = |listing: &Value| -> Vec<String> {
            listing["sessions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s["id"].as_str().unwrap().to_owned())
                .collect()
        };
        let whole = page(None, None, None).await.unwrap().0;
        assert!(whole["next_offset"].is_null());
        let all = ids_of(&whole);
        // Main Chat, then pins, then the newest activity, then the id.
        let rank = |s: &Value| {
            (
                s["main_chat"] != true,
                s["pinned"] != true,
                -s["last_active_at"].as_i64().unwrap_or(0),
                s["id"].as_str().unwrap_or("").to_owned(),
            )
        };
        let rows = whole["sessions"].as_array().unwrap();
        assert!(rows.windows(2).all(|pair| rank(&pair[0]) <= rank(&pair[1])));
        let mine: Vec<&String> = all.iter().filter(|id| ids.contains(id)).collect();
        assert_eq!(mine.len(), 3);
        assert_eq!(
            mine[0], &ids[0],
            "the pinned session leads the caller's sessions"
        );
        assert!(whole["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| ids.iter().any(|id| s["id"] == json!(id)))
            .all(|s| s["run_status"] == "queued"));
        // Pages of two follow the same order, each next_offset naming the next page.
        let mut paged = Vec::new();
        let mut offset = Some(0);
        while let Some(at) = offset {
            let listing = page(Some(2), Some(at), None).await.unwrap().0;
            paged.extend(ids_of(&listing));
            offset = listing["next_offset"].as_u64().map(|next| next as usize);
            assert!(offset.is_none_or(|next| next == at + 2));
        }
        assert_eq!(paged, all);
        let filtered = page(None, None, Some("shared_default")).await.unwrap().0;
        assert_eq!(ids_of(&filtered), all);
        let other = page(None, None, Some("agent-elsewhere")).await.unwrap().0;
        assert!(other["sessions"].as_array().unwrap().is_empty());
        // A sub-agent session under one of them is not listed.
        let child = crate::runtime_tests::conversation(&app).await;
        crate::runtime_tests::queued(&app, &child).await;
        let mut doc = app
            .store
            .get(&key("session", &child))
            .await
            .unwrap()
            .unwrap();
        doc["parent_session_id"] = json!(ids[1]);
        app.store.put(&key("session", &child), &doc).await.unwrap();
        let after = page(None, None, None).await.unwrap().0;
        assert!(
            !ids_of(&after).contains(&child),
            "sub-agent sessions stay out of the list"
        );
        assert_eq!(ids_of(&after), all);
        assert_eq!(
            page(Some(0), None, None).await.unwrap_err().0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            page(Some(101), None, None).await.unwrap_err().0,
            StatusCode::BAD_REQUEST
        );
    }
}

#[cfg(test)]
mod outside_agent_label_tests {
    use super::*;

    /// Only the server's own creation labels a chat; the labelled one is listed without a
    /// message, and neither a client's body nor a later write sets or drops the label.
    #[tokio::test]
    async fn a_chat_of_an_outside_agent_is_labelled_and_listed_while_empty() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let body = json!({"client_request_id":"o1","title":"Claimed",
            "outside_agent":{"name":"Forged","way":"a2a","connection_id":"c"},
            "outside_origin":{"name":"Forged","way":"a2a","connection_id":"c"}});
        let claimed = create_session(State(app.clone()), Json(body))
            .await
            .unwrap()
            .0;
        let claimed = claimed["id"].as_str().unwrap();
        let mut stored = app
            .store
            .get(&key("session", claimed))
            .await
            .unwrap()
            .unwrap();
        assert!(stored.get("outside_agent").is_none() && stored.get("outside_origin").is_none());
        stored["outside_agent"] = json!({"name":"Forged"});
        stored["outside_origin"] = json!({"name":"Forged"});
        app.store
            .put(&key("session", claimed), &stored)
            .await
            .unwrap();

        let mut prepared = prepare_session(&app, &json!({"title":"Claude, 24 December"}))
            .await
            .unwrap();
        let id = prepared.result["id"].as_str().unwrap().to_owned();
        prepared.docs[0].1["outside_agent"] =
            webagent_chat::session::outside_agent_label("<b>Claude</b>", "mcp_tools", "c", "l");
        app.store
            .atomic_docs_event(prepared.docs, &id, "session_created", &prepared.result)
            .await
            .unwrap();
        finish_session_creation(&app.store, &prepared.result)
            .await
            .unwrap();
        let mut stored = app.store.get(&key("session", &id)).await.unwrap().unwrap();
        stored.as_object_mut().unwrap().remove("outside_agent");
        app.store.put(&key("session", &id), &stored).await.unwrap();

        let args = SessionListArgs {
            status: None,
            limit: None,
            offset: None,
            agent: None,
            profile: None,
            groups: None,
            without: None,
        };
        let list = sessions(State(app.clone()), Query(args)).await.unwrap().0;
        let rows = list["sessions"].as_array().unwrap();
        let row = rows.iter().find(|row| row["id"] == json!(id)).unwrap();
        assert_eq!(
            row["outside_agent"],
            json!({"name":"<b>Claude</b>","way":"mcp_tools"})
        );
        assert!(rows.iter().all(|row| row["id"] != json!(claimed)));
    }
}

#[cfg(test)]
mod silent_session_tests {
    use super::*;
    use crate::store::session::ChatSessionStoreExt;
    #[tokio::test]
    async fn private_execution_does_not_create_visible_or_searchable_chat() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let visible = crate::runtime_tests::conversation(&app).await;
        let silent = crate::runtime_tests::conversation(&app).await;
        crate::runtime_tests::queued(&app, &visible).await;
        let mut doc = app
            .store
            .get(&key("session", &silent))
            .await
            .unwrap()
            .unwrap();
        doc["module_silent"] = json!(true);
        doc["title"] = json!("Needle private execution");
        app.store.put(&key("session", &silent), &doc).await.unwrap();
        let listed = sessions(State(app.clone()), Query(SessionListArgs::default()))
            .await
            .unwrap()
            .0;
        assert!(listed["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == visible));
        assert!(!listed["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == silent));
        let searched = app
            .store
            .search_private_sessions("needle", "active", 50, None)
            .await
            .unwrap();
        assert!(searched["results"].as_array().unwrap().is_empty());
        let stats = app
            .store
            .session_statistics_page(false, 0, 100)
            .await
            .unwrap();
        assert!(!stats.0.iter().any(|s| s["id"] == silent));
        assert!(app
            .store
            .get(&key("session", &silent))
            .await
            .unwrap()
            .is_some());
    }
}

#[cfg(test)]
mod session_creation_recovery_tests {
    use super::*;
    use crate::store::session::ChatSessionStoreExt;
    #[tokio::test]
    async fn saved_shared_default_creation_retries_directory_without_duplicate_session_or_event() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.shared_schema().await.unwrap();
        // Fail only the app-plane finalization after the owner-plane commit succeeds.
        sqlx::query("CREATE TRIGGER fixture_directory_failure BEFORE INSERT ON shared_sessions BEGIN SELECT RAISE(ABORT,'fixture directory unavailable'); END")
            .execute(&app.store.app_pool).await.unwrap();
        let body = json!({"client_request_id":"directory-recovery","agent_id":"shared_default","title":"Preserved title"});
        let error = create_session(State(app.clone()), Json(body.clone()))
            .await
            .unwrap_err();
        assert_eq!(error.0, StatusCode::SERVICE_UNAVAILABLE);
        assert!(error.1.contains("same client_request_id"));
        let receipt = app
            .store
            .get("receipt:session:directory-recovery")
            .await
            .unwrap()
            .unwrap();
        let original = receipt["result"].clone();
        let sid = original["id"].as_str().unwrap();
        assert_eq!(
            app.store.get(&key("session", sid)).await.unwrap().unwrap()["title"],
            "Preserved title"
        );
        assert!(app.store.shared_directory(sid).await.unwrap().is_none());
        sqlx::query("DROP TRIGGER fixture_directory_failure")
            .execute(&app.store.app_pool)
            .await
            .unwrap();
        let retried = create_session(State(app.clone()), Json(body.clone()))
            .await
            .unwrap()
            .0;
        assert_eq!(retried, original);
        let directory = app.store.shared_directory(sid).await.unwrap().unwrap();
        assert_eq!(directory["owner_id"], app.store.current_user_id());
        assert_eq!(directory["agent_id"], "shared_default");
        assert_eq!(
            create_session(State(app.clone()), Json(body.clone()))
                .await
                .unwrap()
                .0,
            original
        );
        let events: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM events WHERE session_id=? AND kind='session_created'",
        )
        .bind(sid)
        .fetch_one(&app.store.pool)
        .await
        .unwrap();
        assert_eq!(events, 1);
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM docs WHERE key>='session:' AND key<'session;'",
        )
        .fetch_one(&app.store.pool)
        .await
        .unwrap();
        assert_eq!(count, 1);
        let mut changed = body;
        changed["title"] = json!("Changed retry");
        assert_eq!(
            create_session(State(app.clone()), Json(changed))
                .await
                .unwrap_err()
                .0,
            StatusCode::CONFLICT
        );
    }
    #[tokio::test]
    async fn saved_session_finalization_preserves_conflicting_directory_authority() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let body = json!({"client_request_id":"directory-conflict","title":"Original"});
        let created = create_session(State(app.clone()), Json(body.clone()))
            .await
            .unwrap()
            .0;
        let sid = created["id"].as_str().unwrap();
        sqlx::query("UPDATE shared_sessions SET owner_id='other-owner' WHERE session_id=?")
            .bind(sid)
            .execute(&app.store.app_pool)
            .await
            .unwrap();
        assert_eq!(
            create_session(State(app.clone()), Json(body.clone()))
                .await
                .unwrap_err()
                .0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            app.store.shared_directory(sid).await.unwrap().unwrap()["owner_id"],
            "other-owner"
        );
        assert_eq!(
            app.store
                .get("receipt:session:directory-conflict")
                .await
                .unwrap()
                .unwrap()["result"],
            created
        );
    }

    /// A reused draft is registered in the application directory before its id is handed out,
    /// also when its first registration failed, so its first message finds it.
    #[tokio::test]
    async fn a_reused_draft_is_registered_before_it_is_returned() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.shared_schema().await.unwrap();
        let create = |request: &str| {
            let (app, body) = (app.clone(), json!({"client_request_id":request}));
            async move {
                create_session(State(app), Json(body)).await.unwrap().0["id"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            }
        };
        let sid = create("registered-first").await;
        // As if its registration had failed: the directory row is missing.
        sqlx::query("DELETE FROM shared_sessions WHERE session_id=?")
            .bind(&sid)
            .execute(&app.store.app_pool)
            .await
            .unwrap();
        assert!(app.store.shared_directory(&sid).await.unwrap().is_none());
        assert_eq!(create("registered-again").await, sid);
        assert!(app.store.shared_directory(&sid).await.unwrap().is_some());
    }

    /// Another account's draft and a draft for another agent are never returned: each
    /// account and agent keeps its own.
    #[tokio::test]
    async fn an_untouched_draft_is_reused_only_by_its_account_and_agent() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.shared_schema().await.unwrap();
        let _catalog = crate::runtime_tests::selection_fixture(&app).await;
        let create = |app: App, request: &str, agent: &str| {
            let body = json!({"client_request_id":request,"agent_id":agent});
            async move {
                create_session(State(app), Json(body)).await.unwrap().0["id"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            }
        };
        let mine = create(app.clone(), "mine", "shared_default").await;
        // Another agent: its own chat.
        let other_agent = create(app.clone(), "mine-agent-a", "agent-a").await;
        assert_ne!(other_agent, mine);
        assert_eq!(
            create(app.clone(), "mine-again", "shared_default").await,
            mine
        );
        // Another account: its own chat, never this one.
        let member = app
            .store
            .create_user_account("draft-member", "fixture-only-password-hash")
            .await
            .unwrap();
        let id = member["user_id"].as_str().unwrap().to_owned();
        app.store
            .update_account_access(
                &id,
                1,
                crate::access::AccountStatus::Active,
                app.store.full_user_tier().await,
            )
            .await
            .unwrap();
        app.store
            .set_agent_membership(
                &id,
                "shared_default",
                crate::access::Relationship::Member,
                0,
            )
            .await
            .unwrap();
        let mut other = app.clone();
        other.store = app.store.for_user(&id).await.unwrap();
        let theirs = create(other.clone(), "theirs", "shared_default").await;
        assert_ne!(theirs, mine);
        assert_eq!(
            create(other, "theirs-again", "shared_default").await,
            theirs
        );
    }

    #[tokio::test]
    async fn anonymous_creation_reuses_the_untouched_conversation() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.shared_schema().await.unwrap();
        let first = create_session(
            State(app.clone()),
            Json(json!({"client_request_id":"draft-one"})),
        )
        .await
        .unwrap()
        .0;
        let sid = first["id"].as_str().unwrap().to_owned();
        assert_eq!(
            create_session(
                State(app.clone()),
                Json(json!({"client_request_id":"draft-two"})),
            )
            .await
            .unwrap()
            .0["id"],
            json!(sid)
        );
        // By default for every caller: the old flag, even set to false, changes nothing, and
        // the chat count does not grow.
        let count = app.store.live_session_count().await.unwrap();
        assert_eq!(
            create_session(
                State(app.clone()),
                Json(json!({"client_request_id":"draft-flag-off","reuse_draft":false})),
            )
            .await
            .unwrap()
            .0["id"],
            json!(sid)
        );
        assert_eq!(app.store.live_session_count().await.unwrap(), count);
        // #918: chats of an agent that is off or removed cannot be listed or deleted, so they don't
        // count until it is back. The count inside a transaction says the same.
        use webagent_store_host::session_messaging::SessionMessagingStoreExt;
        for (status, counted) in [("disabled", 0), ("active", count)] {
            sqlx::query("UPDATE agents SET status=?,revision=revision+1 WHERE id='shared_default'")
                .bind(status)
                .execute(&app.store.agent_pool)
                .await
                .unwrap();
            assert_eq!(app.store.live_session_count().await.unwrap(), counted);
            let mut connection = app.store.pool.acquire().await.unwrap();
            let inside = app.store.live_session_count_on(&mut connection).await;
            assert_eq!(inside.unwrap(), counted);
        }
        // An untouched conversation stays out of the session list.
        let listed = sessions(State(app.clone()), Query(SessionListArgs::default()))
            .await
            .unwrap()
            .0;
        assert!(!listed["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"].as_str() == Some(sid.as_str())));
        // A titled creation is a distinct conversation, not the anonymous draft.
        assert_ne!(
            create_session(
                State(app.clone()),
                Json(json!({"client_request_id":"draft-named","title":"Named"})),
            )
            .await
            .unwrap()
            .0["id"],
            json!(sid)
        );
        // The first message gives the draft content, so later creation starts a new one.
        crate::runtime_tests::queued(&app, &sid).await;
        assert_ne!(
            create_session(
                State(app.clone()),
                Json(json!({"client_request_id":"draft-three"})),
            )
            .await
            .unwrap()
            .0["id"],
            json!(sid)
        );
        let listed = sessions(State(app.clone()), Query(SessionListArgs::default()))
            .await
            .unwrap()
            .0;
        assert!(listed["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"].as_str() == Some(sid.as_str())));
    }
}

#[cfg(test)]
mod privacy_notice_tests {
    use super::*;
    #[tokio::test]
    async fn session_creation_rejects_privacy_changes_since_the_notice() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let body = |mode: &str| json!({"client_request_id":"privacy-notice","expected_conversation_privacy":mode});
        assert_eq!(
            create_session(State(app.clone()), Json(body("operator_reviewable")))
                .await
                .unwrap_err()
                .0,
            StatusCode::CONFLICT
        );
        let raw: Vec<u8> =
            sqlx::query_scalar("SELECT metadata FROM agents WHERE id='shared_default'")
                .fetch_one(&app.store.agent_pool)
                .await
                .unwrap();
        let mut metadata = app.store.unseal_agent(&raw).unwrap();
        metadata["member_access"] = json!({"conversation_privacy":"operator_reviewable"});
        sqlx::query("UPDATE agents SET metadata=? WHERE id='shared_default'")
            .bind(app.store.seal_agent(&metadata).unwrap())
            .execute(&app.store.agent_pool)
            .await
            .unwrap();
        assert_eq!(
            create_session(State(app.clone()), Json(body("private")))
                .await
                .unwrap_err()
                .0,
            StatusCode::CONFLICT
        );
        let result = create_session(State(app.clone()), Json(body("operator_reviewable")))
            .await
            .unwrap()
            .0;
        let saved = app
            .store
            .get(&format!("session:{}", result["id"].as_str().unwrap()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(saved["conversation_privacy"], "operator_reviewable");
    }
}
#[cfg(test)]
mod tree_tests {
    use super::{tree_members, TREE_MAX_DEPTH, TREE_MAX_MEMBERS};

    fn node(id: &str, parent: Option<&str>) -> (String, Option<String>) {
        (id.to_owned(), parent.map(str::to_owned))
    }

    #[test]
    fn family_is_the_root_then_its_descendants_breadth_first() {
        let nodes = [
            node("root", None),
            node("b", Some("root")),
            node("a", Some("root")),
            node("a1", Some("a")),
            node("other", None),
        ];
        assert_eq!(tree_members("a1", &nodes), ["root", "a", "b", "a1"]);
        assert_eq!(tree_members("other", &nodes), ["other"]);
    }

    #[test]
    fn a_parent_outside_the_nodes_ends_the_walk_up() {
        // An archived or another agent's parent is not among the nodes.
        let nodes = [node("child", Some("gone")), node("grand", Some("child"))];
        assert_eq!(tree_members("grand", &nodes), ["child", "grand"]);
    }

    #[test]
    fn a_cycle_stops_both_walks() {
        let nodes = [node("x", Some("y")), node("y", Some("x"))];
        let family = tree_members("x", &nodes);
        assert_eq!(family.len(), 2);
    }

    #[test]
    fn depth_and_member_count_are_bounded() {
        let chain: Vec<_> = (0..40)
            .map(|i| {
                let parent = (i > 0).then(|| format!("n{:02}", i - 1));
                (format!("n{i:02}"), parent)
            })
            .collect();
        let family = tree_members("n39", &chain);
        // Up at most TREE_MAX_DEPTH levels, then down at most TREE_MAX_DEPTH levels.
        assert_eq!(family[0], format!("n{:02}", 39 - TREE_MAX_DEPTH));
        assert_eq!(family.len(), TREE_MAX_DEPTH + 1);
        let mut wide = vec![node("root", None)];
        wide.extend((0..250).map(|i| (format!("c{i:03}"), Some("root".to_owned()))));
        assert_eq!(tree_members("root", &wide).len(), TREE_MAX_MEMBERS);
    }
}
#[cfg(test)]
mod notice_detail_tests {
    use super::*;
    use webagent_access_host_storage::AccessRepositoryStore;

    fn notice(run: &str) -> Value {
        json!({"role":"notice","run_id":run,"content":{"text":"needs attention","detail":"full cause",
            "remedy":{"kind":"raise_compaction_trigger","state":"proposed"}}})
    }

    // Members and shared-chat participants never get a notice's full cause; the agent's
    // operator and an installation administrator do. The context fix shows its decision
    // for every reader. The chat reads and the live stream share this one function.
    #[tokio::test]
    async fn only_operators_and_administrators_read_a_notice_detail() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        for (id, role, tier) in [
            ("member", "user", "free"),
            ("participant", "user", "free"),
            ("installadmin", "administrator", "administrator"),
            ("operator", "user", "free"),
        ] {
            let account = json!({"user_id":id,"username":id,"role":role,"tier_id":tier,"status":"active","access_revision":1,"generation":"fixture","is_approved":true});
            sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES(?,?,?)")
                .bind(id)
                .bind(id)
                .bind(app.store.seal_account(&account).unwrap())
                .execute(&app.store.accounts_pool)
                .await
                .unwrap();
        }
        app.store
            .access_repository()
            .manage_agent_member(
                "admin",
                "member",
                "shared_default",
                Some("member"),
                false,
                0,
            )
            .await
            .unwrap();
        app.store
            .access_repository()
            .manage_agent_member(
                "admin",
                "operator",
                "shared_default",
                Some("operator"),
                false,
                0,
            )
            .await
            .unwrap();
        app.store
            .put("context_remedy:run-1", &json!({"state":"approved"}))
            .await
            .unwrap();
        for (reader, sees) in [
            ("member", false),
            ("participant", false),
            ("admin", true),
            ("installadmin", true),
            ("operator", true),
        ] {
            let mut rows = vec![notice("run-1")];
            reader_messages(&app, reader, "shared_default", &mut rows)
                .await
                .unwrap();
            assert_eq!(rows[0]["content"]["detail"].is_string(), sees, "{reader}");
            assert_eq!(rows[0]["content"]["text"], "needs attention", "{reader}");
            assert_eq!(
                rows[0]["content"]["remedy"]["state"], "approved",
                "{reader}"
            );
        }
    }

    // Only those who manage the agent learn that a message passed without a review, whether its
    // review record says so or, for a message from the queue, its stored facts.
    #[tokio::test]
    async fn only_operators_see_that_a_message_was_not_reviewed() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let record = json!({"id":"direct","status":"acceptable","not_reviewed":true});
        app.store
            .put("manager_review:direct", &record)
            .await
            .unwrap();
        let facts = json!({"author_id":"admin","not_reviewed":true});
        app.store.put("message_meta:queued", &facts).await.unwrap();
        for (reader, sees) in [("admin", true), ("visitor", false)] {
            for run in ["direct", "queued"] {
                let id = format!("user:{run}");
                let mut rows = [json!({"id":id,"role":"user","run_id":run,"content":"Hi"})];
                reader_messages(&app, reader, "shared_default", &mut rows)
                    .await
                    .unwrap();
                assert_eq!(rows[0]["not_reviewed"] == true, sees, "{reader} {run}");
                let told = rows[0].to_string().contains("not_reviewed");
                assert_eq!(told, sees, "{reader} {run}");
            }
        }
    }

    // State inspection (its API route and the agent's state_inspect tool) never previews a
    // notice's full cause, whoever asks.
    #[tokio::test]
    async fn state_inspection_previews_leave_out_a_notice_detail() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        sqlx::query(
            "INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES(?,?,'r','notice',?,?)",
        )
        .bind("notice-row")
        .bind(&sid)
        .bind(app.store.seal(&json!({"text":"needs attention","detail":"full cause"})).unwrap())
        .bind(now() as i64)
        .execute(&app.store.pool)
        .await
        .unwrap();
        let args: crate::api::sessions::InspectArgs =
            serde_json::from_value(json!({"resource":"chat","limit":50})).unwrap();
        let page = crate::api::sessions::inspect_state(&app, &sid, &args)
            .await
            .unwrap();
        let text = page.to_string();
        assert!(text.contains("needs attention"), "{text}");
        assert!(!text.contains("full cause"), "{text}");
        // The runs view shows a run's public error, never the raw operator-only cause.
        let raw = "Invalid workflow policy; administrator review required";
        app.store
            .put(
                "run_view:inspect-run",
                &json!({"status":"failed","error":raw}),
            )
            .await
            .unwrap();
        sqlx::query("INSERT INTO run_index(id,session_id,status,updated_at) VALUES(?,?,?,?)")
            .bind("inspect-run")
            .bind(&sid)
            .bind("failed")
            .bind(now() as i64)
            .execute(&app.store.pool)
            .await
            .unwrap();
        let args: crate::api::sessions::InspectArgs =
            serde_json::from_value(json!({"resource":"runs","limit":50})).unwrap();
        let runs = crate::api::sessions::inspect_state(&app, &sid, &args)
            .await
            .unwrap()
            .to_string();
        assert!(runs.contains("inspect-run"), "{runs}");
        assert!(!runs.contains(raw), "{runs}");
    }
}

#[cfg(test)]
mod session_visit_tests {
    use super::*;
    use crate::shared_chat::{AccessKind, SessionAccess};

    /// The owner's app as `actor` reaches the chat with access `kind`.
    fn as_access(app: &App, sid: &str, actor: &str, kind: AccessKind) -> App {
        let mut scoped = app.clone();
        scoped.chat_actor = Some(actor.to_owned());
        scoped.chat_access = Some(SessionAccess {
            actor_id: actor.to_owned(),
            owner_id: app.store.current_user_id().to_owned(),
            session_id: sid.to_owned(),
            agent_id: "shared_default".into(),
            kind,
            viewer: webagent_chat::controls::Viewer::level("operator"),
            history: webagent_access::chat_people::HistoryFrom::Whole,
        });
        scoped
    }

    /// A chat keep-alive follows, with no visit recorded yet.
    async fn followed_chat(app: &App) -> String {
        let sid = crate::runtime_tests::conversation(app).await;
        app.store
            .put(&format!("keep_alive:{sid}"), &json!({"stopped":false}))
            .await
            .unwrap();
        sid
    }

    async fn visit_marker(app: &App, sid: &str) -> Option<Value> {
        app.store
            .get(&format!("keep_alive_visit:{sid}"))
            .await
            .unwrap()
    }

    /// The owner marks a visit.
    #[tokio::test]
    async fn the_owner_marks_a_visit() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = followed_chat(&app).await;
        let owner = app.store.current_user_id().to_owned();
        let scoped = as_access(&app, &sid, &owner, AccessKind::Owner);
        let answer = session_visit(State(scoped), Path(sid.clone()))
            .await
            .unwrap();
        assert_eq!(answer.0["recorded"], true);
        assert!(visit_marker(&app, &sid).await.is_some());
    }

    /// Somebody who joined marks a visit, staff too.
    #[tokio::test]
    async fn people_who_joined_mark_a_visit() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        for (user, kind) in [
            ("participant-user", AccessKind::Participant),
            ("staff-user", AccessKind::Staff),
        ] {
            let sid = followed_chat(&app).await;
            let scoped = as_access(&app, &sid, user, kind);
            let answer = session_visit(State(scoped), Path(sid.clone()))
                .await
                .unwrap();
            assert_eq!(answer.0["recorded"], true);
            assert!(visit_marker(&app, &sid).await.is_some());
        }
    }
}
