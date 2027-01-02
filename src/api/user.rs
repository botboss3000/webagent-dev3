//! Route each person's chat request to that person's storage. This is the
//! boundary that keeps one user's conversations out of another user's view.
use crate::store::session::ChatSessionStoreExt;
#[cfg(test)]
use crate::store::session::FollowupQueueStoreExt;
use crate::store::StoreRootExt;
use crate::State;
use crate::{App, ChatBrowserBody, InspectArgs, SessionAbilityBody, SessionModeBody};
use axum::{
    extract::{Path, Query},
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use serde_json::Value;
use std::collections::HashMap;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_chat::controls::Action;
use webagent_chat_host_storage::SharedChatStore;
use webagent_notifications_host_storage::UserNotices;

async fn session_app(app: App, session_id: &str) -> Result<App, crate::ApiError> {
    session_app_lifecycle(app, session_id, false).await
}
async fn session_app_lifecycle(
    app: App,
    session_id: &str,
    lifecycle: bool,
) -> Result<App, crate::ApiError> {
    if lifecycle {
        crate::shared_chat::scope_lifecycle(app, session_id).await
    } else {
        crate::shared_chat::scope(app, session_id).await
    }
    .map_err(session_access_error)
}
fn session_access_error(error: anyhow::Error) -> crate::ApiError {
    if error
        .downcast_ref::<crate::shared_chat::SessionAuthorityDenied>()
        .is_some()
    {
        crate::ApiError(
            axum::http::StatusCode::FORBIDDEN,
            "Conversation authority unavailable".into(),
        )
    } else if webagent_host_core::retryable_capacity(&error) {
        // A full account-database budget, a pool timeout or no thread says nothing about the
        // chat: the retryable 503 every other route gives, not "not found" (a client would
        // give up on a chat it was just handed, or leave another draft behind).
        crate::ApiError::from(error)
    } else {
        crate::ApiError(
            axum::http::StatusCode::NOT_FOUND,
            "Session not found".into(),
        )
    }
}
/// Refuses everybody but the chat's owner.
fn guard_owner(app: &App) -> Result<(), crate::ApiError> {
    let Some(access) = app.chat_access.as_ref() else {
        return Ok(());
    };
    if !access.is_owner() {
        return Err(crate::ApiError(
            axum::http::StatusCode::FORBIDDEN,
            "Conversation access does not permit this action".into(),
        ));
    }
    Ok(())
}
/// The control a handler needs, for the handlers wrapped by the macros below.
fn handler_action(handler: &str) -> Option<Action> {
    Some(match handler {
        "undo_session_api" => Action::Undo,
        "fork_session_api" => Action::Fork,
        "chat_model_set" => Action::Model,
        "upload_describe" => Action::Attach,
        "voice_audio" => Action::Dictation,
        _ => return None,
    })
}
/// Refuses a handler whose control this chat's reader does not hold.
async fn guard_control(app: &App, handler: &str) -> Result<(), crate::ApiError> {
    match handler_action(handler) {
        Some(action) => crate::chat_config::require(app, action).await,
        None => Ok(()),
    }
}
/// Refuses a run outside the reader's part of the chat, as one that does not exist.
async fn require_seen_run(app: &App, run_id: &str) -> Result<(), crate::ApiError> {
    if crate::shared_chat::sees_run(app, run_id).await? {
        return Ok(());
    }
    Err(crate::ApiError(
        axum::http::StatusCode::NOT_FOUND,
        "Run not found".into(),
    ))
}
/// Refuses a change to something of the whole chat to somebody who sees only a part of it.
fn require_whole_chat(app: &App) -> Result<(), crate::ApiError> {
    if crate::shared_chat::sees_part(app) {
        return Err(crate::ApiError(
            axum::http::StatusCode::FORBIDDEN,
            "You see this chat from when you joined, so this is not available to you".into(),
        ));
    }
    Ok(())
}
async fn run_app(app: App, run_id: &str) -> Result<App, crate::ApiError> {
    let actor = crate::shared_chat::actor(&app).to_owned();
    let mut candidates = vec![app.clone()];
    for entry in app.store.shared_sessions_for(&actor).await? {
        if let Some(owner) = entry["owner_id"].as_str() {
            let mut scoped = app.clone();
            scoped.store = app.store.for_user(owner).await?;
            scoped.chat_actor = Some(actor.clone());
            candidates.push(scoped);
        }
    }
    for candidate in candidates {
        if let Ok(run) = candidate.run(run_id).await {
            if run["history_removed"] == true {
                return Err(crate::conflict(
                    "This run was removed by Undo and cannot be controlled",
                ));
            }
            if let Some(sid) = run["session_id"].as_str() {
                let scoped = session_app(candidate, sid).await?;
                require_seen_run(&scoped, run_id).await?;
                return Ok(scoped);
            }
        }
    }
    Err(crate::ApiError(
        axum::http::StatusCode::NOT_FOUND,
        "Run not found".into(),
    ))
}
trait SessionPath {
    fn session_id(&self) -> &str;
}
impl SessionPath for String {
    fn session_id(&self) -> &str {
        self
    }
}
impl SessionPath for (String, String) {
    fn session_id(&self) -> &str {
        &self.0
    }
}
macro_rules! json_arg {
    ($name:ident => $inner:ident) => {
        async fn $name(Extension(app): Extension<App>, Json(body): Json<Value>) -> Response {
            crate::$inner(State(app), Json(body)).await.into_response()
        }
    };
}
macro_rules! path_arg {
    ($name:ident => $inner:ident, $path:ty) => {
        async fn $name(Extension(app): Extension<App>, Path(path): Path<$path>) -> Response {
            let app = match session_app(app, path.session_id()).await {
                Ok(app) => app,
                Err(error) => return error.into_response(),
            };
            let private = matches!(
                stringify!($inner),
                "background_task_metadata_api"
                    | "state_inspect_api"
                    | "source_review"
                    | "memory_list"
                    | "memory_delete"
            );
            if private {
                if let Err(error) = guard_owner(&app) {
                    return error.into_response();
                }
            }
            if let Err(error) = guard_control(&app, stringify!($inner)).await {
                return error.into_response();
            }
            crate::$inner(State(app), Path(path)).await.into_response()
        }
    };
}
macro_rules! path_json {
    ($name:ident => $inner:ident, $path:ty, $body:ty) => {
        async fn $name(
            Extension(app): Extension<App>,
            Path(path): Path<$path>,
            Json(body): Json<$body>,
        ) -> Response {
            let app = match session_app(app, path.session_id()).await {
                Ok(app) => app,
                Err(error) => return error.into_response(),
            };
            let owner_only = matches!(
                stringify!($inner),
                "archive_session_api"
                    | "unarchive_session_api"
                    | "patch_session_api"
                    | "memory_save"
                    | "voice_audio"
                    | "voice_reply"
                    | "undo_session_api"
                    | "fork_session_api"
            );
            if owner_only {
                if let Err(error) = guard_owner(&app) {
                    return error.into_response();
                }
            }
            if let Err(error) = guard_control(&app, stringify!($inner)).await {
                return error.into_response();
            }
            crate::$inner(State(app), Path(path), Json(body))
                .await
                .into_response()
        }
    };
}
async fn sessions(
    Extension(app): Extension<App>,
    identity: Option<Extension<Value>>,
    Query(mut args): Query<crate::SessionListArgs>,
) -> Response {
    // A website's chat lists its own agent's sessions only, whatever it asks for.
    if let Some(agent) = identity.as_ref().and_then(|v| v.0["_embed_agent"].as_str()) {
        args.agent = Some(agent.to_owned());
    }
    match crate::sessions(State(app), Query(args)).await {
        Ok(value) => value.into_response(),
        Err(e) => e.into_response(),
    }
}
/// How long one `POST /sessions/group` call works before it answers; the page calls again for the rest.
const GROUP_CHANGE_SECONDS: u64 = 10;
/// Settles, un-settles, archives or un-archives every session of one group, each through the same
/// scope, owner check and handler as its own request. Answers how many changed, the ones that
/// could not be (`failed`), and whether some are left (`more`).
async fn session_group_change(
    Extension(app): Extension<App>,
    Json(change): Json<crate::api::chat_sessions::GroupChange>,
) -> Response {
    use crate::api::chat_sessions::{group_targets, GroupAction};
    let targets = match group_targets(&app, &change).await {
        Ok(targets) => targets,
        Err(error) => return error.into_response(),
    };
    let until = tokio::time::Instant::now() + std::time::Duration::from_secs(GROUP_CHANGE_SECONDS);
    let total = targets.len();
    let (mut changed, mut failed) = (0, Vec::new());
    for (id, revision) in targets {
        if tokio::time::Instant::now() >= until {
            break;
        }
        let one = async {
            let app = session_app_lifecycle(app.clone(), &id, true).await?;
            guard_owner(&app)?;
            let request = uuid::Uuid::new_v4().to_string();
            let settle = |settled| crate::store::session::SessionPatch {
                client_request_id: request.clone(),
                expected_revision: revision,
                title: None,
                pinned: None,
                settled: Some(settled),
                flag_dismissed: None,
                flag_run_id: None,
            };
            let lifecycle = crate::store::session::SessionLifecycle {
                client_request_id: request.clone(),
                expected_revision: revision,
            };
            let (app, id) = (State(app), Path(id.clone()));
            match change.action {
                GroupAction::Settle => crate::patch_session_api(app, id, Json(settle(true))).await,
                GroupAction::Unsettle => {
                    crate::patch_session_api(app, id, Json(settle(false))).await
                }
                GroupAction::Archive => crate::archive_session_api(app, id, Json(lifecycle)).await,
                GroupAction::Unarchive => {
                    crate::unarchive_session_api(app, id, Json(lifecycle)).await
                }
            }
        };
        match one.await {
            Ok(_) => changed += 1,
            Err(error) => failed.push(serde_json::json!({"id": id, "error": error.1})),
        }
    }
    let more = changed + failed.len() < total;
    Json(serde_json::json!({"changed": changed, "failed": failed, "more": more})).into_response()
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionStatisticsArgs {
    status: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
}
/// The most joined chats the all-sessions page lists.
const JOINED_CHATS: usize = 200;
/// The chats of other people the caller is in, newest first.
async fn joined_chats(app: &App) -> anyhow::Result<Vec<Value>> {
    let actor = crate::shared_chat::actor(app);
    let mut entries = app.store.shared_sessions_for(actor).await?;
    entries.retain(|entry| entry["owner_id"] != actor);
    let mut rows =
        crate::api::chat_sessions::directory_rows(app, &entries, Some(false), None).await?;
    rows.sort_by_key(|row| std::cmp::Reverse(row["last_active_at"].as_i64()));
    rows.truncate(JOINED_CHATS);
    for row in &mut rows {
        row["usage"] = Value::Null;
    }
    Ok(rows)
}
async fn session_statistics(
    Extension(app): Extension<App>,
    Query(args): Query<SessionStatisticsArgs>,
) -> Response {
    async fn read(app: App, args: SessionStatisticsArgs) -> crate::Api {
        let archived = match args.status.as_deref().unwrap_or("active") {
            "active" => false,
            "archived" => true,
            _ => return Err(crate::bad("Invalid session status")),
        };
        let limit = args.limit.unwrap_or(100);
        if !(1..=100).contains(&limit) {
            return Err(crate::bad("Invalid statistics limit"));
        }
        let (page, next) = app
            .store
            .session_statistics_page(archived, args.offset.unwrap_or(0), limit)
            .await?;
        // The controls the caller holds on each agent, `None` where they are not admitted.
        let mut admitted = HashMap::new();
        let mut sessions = Vec::new();
        for mut item in page {
            let agent = item["agent_id"].as_str().unwrap_or("shared_default");
            if !admitted.contains_key(agent) {
                let access = app
                    .store
                    .live_access(app.store.current_user_id(), agent)
                    .await
                    .ok()
                    .filter(|access| access.admitted());
                let held = match &access {
                    Some(access) => Some(
                        crate::chat_config::chat(&app.store, agent)
                            .await?
                            .held(&webagent_chat::controls::Viewer::of(access)),
                    ),
                    None => None,
                };
                admitted.insert(agent.to_owned(), held);
            }
            if let Some(held) = &admitted[agent] {
                item["usage"] = held.usage(item["usage"].take());
                sessions.push(item);
            }
        }
        crate::api::chat_sessions::add_live_runs(&app, &mut sessions).await?;
        crate::api::chat_sessions::mark_shared_with(&app, &mut sessions).await?;
        // The first page also lists the chats of other people the caller is in, without figures.
        if !archived && args.offset.unwrap_or(0) == 0 {
            sessions.extend(joined_chats(&app).await?);
        }
        Ok(Json(
            serde_json::json!({"sessions":sessions,"next_offset":next,
            "flags":crate::api::chat_sessions::flag_catalog(),"server_time":crate::now()}),
        ))
    }
    read(app, args).await.into_response()
}

async fn session_search(
    Extension(app): Extension<App>,
    identity: Option<Extension<Value>>,
    Query(args): Query<crate::SessionSearchArgs>,
) -> Response {
    let result = crate::api::chat_sessions::session_search_scoped(
        app,
        args,
        identity.as_ref().and_then(|v| v.0["_embed_agent"].as_str()),
    )
    .await;
    match result {
        Ok(mut value) => {
            if let Some(agent) = identity.as_ref().and_then(|v| v.0["_embed_agent"].as_str()) {
                if let Some(items) = value.0["results"].as_array_mut() {
                    items.retain(|s| s["agent_id"].as_str().unwrap_or("shared_default") == agent);
                }
            }
            value.into_response()
        }
        Err(e) => e.into_response(),
    }
}
async fn create_session(Extension(app): Extension<App>, Json(mut body): Json<Value>) -> Response {
    // Only the audit launcher names an auditor chat: it skips a person's mode and model limits.
    if let Some(fields) = body.as_object_mut() {
        fields.remove("audit_id");
        fields.remove("audit_builder_session_id");
    }
    crate::create_session(State(app), Json(body))
        .await
        .into_response()
}
async fn direct_message(Extension(app): Extension<App>, Json(body): Json<Value>) -> Response {
    crate::api::direct_messages::send(State(app), Json(body))
        .await
        .into_response()
}
/// The conversation snapshot: the same session and access guard as `path_arg!`, plus the
/// optional delta query (`since`, `history_revision`) the chat client's cache sends.
async fn snapshot(
    Extension(app): Extension<App>,
    Path(path): Path<String>,
    Query(args): Query<crate::SnapshotArgs>,
) -> Response {
    let app = match session_app(app, path.session_id()).await {
        Ok(app) => app,
        Err(error) => return error.into_response(),
    };
    crate::snapshot_query(State(app), Path(path), Query(args))
        .await
        .into_response()
}
/// The More shelf's sub-agent tree: the snapshot's session and access guard; the embedded
/// widget's credential gets no members.
async fn session_tree(
    Extension(app): Extension<App>,
    identity: Option<Extension<Value>>,
    Path(path): Path<String>,
) -> Response {
    let app = match session_app(app, path.session_id()).await {
        Ok(app) => app,
        Err(error) => return error.into_response(),
    };
    if let Err(error) = crate::chat_config::require(&app, Action::SubAgents).await {
        return error.into_response();
    }
    let embedded = identity
        .as_ref()
        .is_some_and(|value| value.0["_embed_agent"].is_string());
    crate::session_tree_api(State(app), Path(path), embedded)
        .await
        .into_response()
}
/// The owner's auditor launch rows (role, auditor chat, status, verdict) of one builder chat;
/// the embedded widget's credential gets none.
async fn session_audit_launches(
    Extension(app): Extension<App>,
    identity: Option<Extension<Value>>,
    Path(path): Path<String>,
) -> Response {
    let app = match session_app(app, path.session_id()).await {
        Ok(app) => app,
        Err(error) => return error.into_response(),
    };
    let embedded = identity
        .as_ref()
        .is_some_and(|value| value.0["_embed_agent"].is_string());
    // The build audit lives in the administrator build only; other builds have no auditor chats.
    #[cfg(all(unix, feature = "administrator"))]
    match crate::api::audit_watch::session_launches_api(
        app,
        path.session_id().to_string(),
        embedded,
    )
    .await
    {
        Ok(rows) => axum::Json(rows).into_response(),
        Err(status) => status.into_response(),
    }
    #[cfg(not(all(unix, feature = "administrator")))]
    {
        let _ = (app, embedded);
        axum::Json(serde_json::json!({"launches": []})).into_response()
    }
}
path_arg!(first_message => first_message, String);
path_arg!(background_task_metadata => background_task_metadata_api, (String,String));
path_json!(session_undo => undo_session_api, String, crate::store::conversation_history::HistoryRequest);
path_json!(session_fork => fork_session_api, String, crate::store::conversation_history::HistoryRequest);
async fn session_patch(
    Extension(app): Extension<App>,
    Path(id): Path<String>,
    Json(body): Json<crate::store::session::SessionPatch>,
) -> Response {
    let app = if body.settled_only() {
        match session_app(app.clone(), &id).await {
            Ok(app) => Ok(app),
            Err(error) if error.0 == axum::http::StatusCode::NOT_FOUND => {
                session_app_lifecycle(app, &id, true).await
            }
            Err(error) => Err(error),
        }
    } else {
        session_app(app, &id).await
    };
    let app = match app {
        Ok(app) => app,
        Err(error) => return error.into_response(),
    };
    if let Err(error) = guard_owner(&app) {
        return error.into_response();
    }
    if let Err(error) = guard_control(&app, "patch_session_api").await {
        return error.into_response();
    }
    crate::patch_session_api(State(app), Path(id), Json(body))
        .await
        .into_response()
}
async fn session_lifecycle(
    app: App,
    id: String,
    body: crate::store::session::SessionLifecycle,
    unarchive: bool,
) -> Response {
    let app = match session_app_lifecycle(app, &id, true).await {
        Ok(app) => app,
        Err(error) => return error.into_response(),
    };
    if let Err(error) = guard_owner(&app) {
        return error.into_response();
    }
    if unarchive {
        crate::unarchive_session_api(State(app), Path(id), Json(body))
            .await
            .into_response()
    } else {
        crate::archive_session_api(State(app), Path(id), Json(body))
            .await
            .into_response()
    }
}
async fn session_archive(
    Extension(app): Extension<App>,
    Path(id): Path<String>,
    Json(body): Json<crate::store::session::SessionLifecycle>,
) -> Response {
    session_lifecycle(app, id, body, false).await
}
async fn session_unarchive(
    Extension(app): Extension<App>,
    Path(id): Path<String>,
    Json(body): Json<crate::store::session::SessionLifecycle>,
) -> Response {
    session_lifecycle(app, id, body, true).await
}
async fn session_delete(
    Extension(app): Extension<App>,
    Path(id): Path<String>,
    Json(body): Json<crate::store::session::SessionLifecycle>,
) -> Response {
    let app = match crate::shared_chat::scope_delete(app, &id)
        .await
        .map_err(session_access_error)
    {
        Ok(app) => app,
        Err(error) => return error.into_response(),
    };
    if let Err(error) = guard_owner(&app) {
        return error.into_response();
    }
    crate::delete_session_api(State(app), Path(id), Json(body))
        .await
        .into_response()
}
/// The Broker chip's session scope: anyone who can view the session reads it; clearing,
/// stopping, cancelling and auditing again are the chat owner's (broker actions also check
/// Administrator ability permissions).
async fn chip_app(app: App, sid: &str, write: bool) -> Result<App, crate::ApiError> {
    let app = session_app(app, sid).await?;
    if write {
        guard_owner(&app)?;
    }
    Ok(app)
}
/// The chat's task panel: anyone who can view the session reads its task list; anyone who
/// can send in it edits.
async fn tasks_read(Extension(app): Extension<App>, Path(sid): Path<String>) -> Response {
    let app = match session_app(app, &sid).await {
        Ok(app) => app,
        Err(error) => return error.into_response(),
    };
    if let Err(error) = crate::chat_config::require(&app, Action::Tasks).await {
        return error.into_response();
    }
    // The list is the whole chat's: somebody who sees a part of it gets an empty one.
    if crate::shared_chat::sees_part(&app) {
        return Json(serde_json::json!({"revision":0,"list":null,"requests":[],"history":[]}))
            .into_response();
    }
    crate::api::task_list::read(&app, &sid)
        .await
        .into_response()
}
/// The chat's Issues panel: the issue tracker entries with an occurrence in this chat
/// (filed here, or friction detected in its runs). Administrators only, like the tracker.
async fn issues_read(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Path(sid): Path<String>,
) -> Response {
    let result: Result<_, crate::ApiError> = async {
        crate::phase3_api::administrator(&app, &identity).await?;
        let app = session_app(app, &sid).await?;
        let tracker = webagent_issue_reporting::Issues::open(&app.store.root).await?;
        let mut entries = tracker.session_entries(&sid).await?;
        // An entry does not say which run it is about: somebody who sees a part of the chat
        // gets none.
        if crate::shared_chat::sees_part(&app) {
            entries = serde_json::json!({"entries": []});
        }
        Ok(entries)
    }
    .await;
    match result {
        Ok(entries) => Json(entries).into_response(),
        Err(error) => error.into_response(),
    }
}
/// The answer on a "Send this issue report?" card: the chat's own access rules, then the
/// Issue Reporting module's answer (`crates/modules/issue_reporting/host/api.rs`).
async fn issue_report_answer(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Path((sid, id)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Response {
    let result: Result<Value, crate::ApiError> = async {
        let app = session_app(app, &sid).await?;
        crate::api::issues_admin::consent_answer(&app, &identity, &sid, &id, &body).await
    }
    .await;
    match result {
        Ok(answer) => Json(answer).into_response(),
        Err(error) => error.into_response(),
    }
}
/// "Report an issue" on a message: files its run in one press; `{note}` adds the person's words to
/// the report they filed.
async fn run_report(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Path((sid, rid)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Response {
    let result: Result<Value, crate::ApiError> = async {
        let app = session_app(app, &sid).await?;
        crate::chat_config::require(&app, Action::Report).await?;
        require_seen_run(&app, &rid).await?;
        let note = body["note"].as_str();
        crate::api::issues_admin::report_run(&app, &identity, &sid, &rid, note).await
    }
    .await;
    match result {
        Ok(answer) => Json(answer).into_response(),
        Err(error) => error.into_response(),
    }
}
async fn actions_read(Extension(app): Extension<App>, Path(sid): Path<String>) -> Response {
    let app = match session_app(app, &sid).await {
        Ok(app) => app,
        Err(error) => return error.into_response(),
    };
    if let Err(error) = crate::chat_config::require(&app, Action::Actions).await {
        return error.into_response();
    }
    let actions = async {
        let mut actions = crate::actions::panel_list(&app.store, Some(&sid), None).await?;
        crate::shared_chat::retain_seen(&app, &mut actions, "run_id").await?;
        // The requests an action answers may quote the part this reader does not see.
        if crate::shared_chat::sees_part(&app) {
            for action in &mut actions {
                action["requests"] = serde_json::json!([]);
            }
        }
        anyhow::Ok(actions)
    };
    match actions.await {
        Ok(actions) => Json(serde_json::json!({"actions": actions})).into_response(),
        Err(error) => crate::ApiError::from(error).into_response(),
    }
}
async fn actions_resolve(
    Extension(app): Extension<App>,
    Path((sid, id)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Response {
    let app = match session_app(app, &sid).await {
        Ok(app) => app,
        Err(error) => return error.into_response(),
    };
    if let Err(error) = guard_owner(&app) {
        return error.into_response();
    }
    if let Err(error) = crate::chat_config::require(&app, Action::Actions).await {
        return error.into_response();
    }
    resolved(
        crate::actions::panel_resolve(
            &app.store,
            Some(&sid),
            &id,
            body["state"].as_str().unwrap_or(""),
        )
        .await,
    )
}
/// The caller's own actions on one agent (`?agent=`) or all of them, for the agent and
/// administrator pages.
async fn actions_all(
    Extension(app): Extension<App>,
    Query(args): Query<HashMap<String, String>>,
) -> Response {
    match crate::actions::panel_list(&app.store, None, args.get("agent").map(String::as_str)).await
    {
        Ok(actions) => match held_actions(&app, actions).await {
            Ok(actions) => Json(serde_json::json!({"actions": actions})).into_response(),
            Err(error) => crate::ApiError::from(error).into_response(),
        },
        Err(error) => crate::ApiError::from(error).into_response(),
    }
}
/// The caller's actions on the agents where their level has Recorded actions.
async fn held_actions(app: &App, actions: Vec<Value>) -> anyhow::Result<Vec<Value>> {
    let mut known: HashMap<String, bool> = HashMap::new();
    let mut shown = Vec::with_capacity(actions.len());
    for action in actions {
        let agent = action["agent_id"].as_str().unwrap_or("shared_default");
        let held = match known.get(agent) {
            Some(held) => *held,
            None => {
                let held = match app
                    .store
                    .live_access(app.store.current_user_id(), agent)
                    .await
                {
                    Ok(access) if access.admitted() => crate::chat_config::chat(&app.store, agent)
                        .await?
                        .held(&webagent_chat::controls::Viewer::of(&access))
                        .allows(Action::Actions),
                    _ => false,
                };
                known.insert(agent.to_owned(), held);
                held
            }
        };
        if held {
            shown.push(action);
        }
    }
    Ok(shown)
}
async fn actions_resolve_own(
    Extension(app): Extension<App>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    resolved(
        crate::actions::panel_resolve(&app.store, None, &id, body["state"].as_str().unwrap_or(""))
            .await,
    )
}
fn resolved(result: anyhow::Result<Option<Value>>) -> Response {
    match result {
        Ok(Some(action)) => Json(serde_json::json!({"action": action})).into_response(),
        Ok(None) => crate::ApiError(
            axum::http::StatusCode::CONFLICT,
            "Action is not uncertain".into(),
        )
        .into_response(),
        Err(error) => crate::ApiError::from(error).into_response(),
    }
}
async fn tasks_write(
    Extension(app): Extension<App>,
    Path(sid): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let app = match session_app(app, &sid).await {
        Ok(app) => app,
        Err(error) => return error.into_response(),
    };
    if let Err(error) = crate::chat_config::require(&app, Action::Tasks).await {
        return error.into_response();
    }
    if let Err(error) = require_whole_chat(&app) {
        return error.into_response();
    }
    crate::api::task_list::write(&app, &sid, &body)
        .await
        .into_response()
}
async fn build_tasks_list(Extension(app): Extension<App>, Path(sid): Path<String>) -> Response {
    match chip_app(app, &sid, false).await {
        Ok(app) => crate::api::build_tasks::list(&app, &sid)
            .await
            .into_response(),
        Err(error) => error.into_response(),
    }
}
async fn build_tasks_clear(Extension(app): Extension<App>, Path(sid): Path<String>) -> Response {
    match chip_app(app, &sid, true).await {
        Ok(app) => crate::api::build_tasks::clear(&app, &sid, None)
            .await
            .into_response(),
        Err(error) => error.into_response(),
    }
}
async fn build_task_detail(
    Extension(app): Extension<App>,
    Path((sid, task_id)): Path<(String, String)>,
) -> Response {
    match chip_app(app, &sid, false).await {
        Ok(app) => {
            let can_write = guard_owner(&app).is_ok();
            crate::api::build_tasks::detail(&app, &sid, &task_id, can_write)
                .await
                .into_response()
        }
        Err(error) => error.into_response(),
    }
}
async fn build_task_clear(
    Extension(app): Extension<App>,
    Path((sid, task_id)): Path<(String, String)>,
) -> Response {
    match chip_app(app, &sid, true).await {
        Ok(app) => crate::api::build_tasks::clear(&app, &sid, Some(&task_id))
            .await
            .into_response(),
        Err(error) => error.into_response(),
    }
}
async fn build_task_cancel(
    Extension(app): Extension<App>,
    Path((sid, task_id)): Path<(String, String)>,
) -> Response {
    match chip_app(app, &sid, true).await {
        Ok(app) => crate::api::build_tasks::cancel(&app, &sid, &task_id)
            .await
            .into_response(),
        Err(error) => error.into_response(),
    }
}
async fn build_task_audit_rerun(
    Extension(app): Extension<App>,
    Path((sid, task_id)): Path<(String, String)>,
) -> Response {
    match chip_app(app, &sid, true).await {
        Ok(app) => crate::api::build_tasks::audit_rerun(&app, &sid, &task_id)
            .await
            .into_response(),
        Err(error) => error.into_response(),
    }
}
async fn build_job_stop(
    Extension(app): Extension<App>,
    Path((sid, task_id, job_id)): Path<(String, String, String)>,
) -> Response {
    match chip_app(app, &sid, true).await {
        Ok(app) => crate::api::build_tasks::stop(&app, &sid, &task_id, &job_id)
            .await
            .into_response(),
        Err(error) => error.into_response(),
    }
}
path_arg!(diagnostics => run_diagnostics_api, (String, String));
path_arg!(progress => run_progress_api, (String, String));
path_arg!(issues => session_issues_api, String);
path_arg!(chat_controls => chat_controls_get, String);
path_arg!(chat_usage => chat_usage_get, String);
path_json!(chat_model => chat_model_set, String, crate::api::ChatModelBody);
path_arg!(mode_get => session_mode_get, String);
path_arg!(visit => session_visit, String);
path_json!(mode_set => session_mode_set, String, SessionModeBody);
path_json!(browser_set => session_browser_set, String, ChatBrowserBody);
path_arg!(abilities => session_abilities, String);
path_json!(ability_set => session_ability_set, (String, String), SessionAbilityBody);
path_json!(send => send_route, String, Value);
path_json!(voice_audio => voice_audio, String, Value);
path_arg!(voice_capabilities => voice_capabilities,String);
path_json!(voice_reply => voice_reply, String, Value);
/// Identity's voice picker samples; any signed-in user may hear the fixed introductions.
async fn voice_sample(Extension(app): Extension<App>, Path(voice): Path<String>) -> Response {
    crate::voice_sample(State(app), Path(voice))
        .await
        .into_response()
}
path_arg!(attachment => attachment_get, (String, String));
/// Administrator-only rewrite of the caller's stored records (see `compact_storage`).
async fn storage_compact(Extension(app): Extension<App>, Json(body): Json<Value>) -> Response {
    crate::api::uploads::compact_storage(&app, &body)
        .await
        .into_response()
}
/// The storage panel: preview (`dry_run`) or run cleanup actions on the caller's sessions.
async fn storage_cleanup(Extension(app): Extension<App>, Json(body): Json<Value>) -> Response {
    crate::api::storage_cleanup::cleanup(&app, &body)
        .await
        .into_response()
}
/// The caller's largest sessions, for picking in the storage panel.
async fn storage_sessions(Extension(app): Extension<App>) -> Response {
    crate::api::storage_cleanup::largest(&app)
        .await
        .into_response()
}
/// The caller's saved automatic cleanup.
async fn storage_policy(Extension(app): Extension<App>) -> Response {
    crate::api::storage_cleanup::policy_get(&app)
        .await
        .into_response()
}
async fn storage_policy_put(Extension(app): Extension<App>, Json(body): Json<Value>) -> Response {
    crate::api::storage_cleanup::policy_put(&app, &body)
        .await
        .into_response()
}
/// The caller's own app notifications, without the types they keep off the page.
async fn notices(Extension(app): Extension<App>) -> crate::Api {
    let mut page = app.store.notices().await?;
    let pool = &app.store.0.core.app_pool;
    let (choices, _) =
        webagent_notifications::choices::read(pool, app.store.current_user_id()).await?;
    choices.keep_notices(&mut page);
    Ok(Json(page))
}
/// Mark one notification (`{"id": n}`) or all (`{}`) read.
async fn notices_read(Extension(app): Extension<App>, Json(body): Json<Value>) -> Response {
    let id = match body.get("id") {
        None | Some(Value::Null) => None,
        Some(value) => match value.as_i64() {
            Some(id) => Some(id),
            None => return crate::bad("Invalid notification").into_response(),
        },
    };
    match app.store.mark_notices_read(id).await {
        Ok(marked) => Json(serde_json::json!({"marked": marked})).into_response(),
        Err(error) => crate::ApiError::from(error).into_response(),
    }
}
/// Ask for one health probe of the model named by a model-problem notification (`{"id": n}`).
/// Anyone who received the notification may use it.
async fn notices_check(Extension(app): Extension<App>, Json(body): Json<Value>) -> Response {
    let Some(id) = body.get("id").and_then(Value::as_i64) else {
        return crate::bad("Invalid notification").into_response();
    };
    let notice = match app.store.notice_body(id).await {
        Ok(Some(notice)) => notice,
        Ok(None) => {
            return crate::ApiError(
                axum::http::StatusCode::NOT_FOUND,
                "Notification not found".into(),
            )
            .into_response()
        }
        Err(error) => return crate::ApiError::from(error).into_response(),
    };
    if notice["kind"] != "model_inactive" || notice["action"] != "check_model" {
        return crate::bad("Check now is not available for this notification").into_response();
    }
    let Some(target) = notice["target"]
        .as_str()
        .filter(|target| !target.is_empty())
    else {
        return crate::bad("Check now is not available for this notification").into_response();
    };
    let requester = app.store.current_user_id().to_owned();
    match app
        .store
        .models_repository()
        .probe_closed(&requester, target)
        .await
    {
        Ok(false) => {}
        Ok(true) => return crate::bad(webagent_models::api::health::CLOSED).into_response(),
        Err(error) => return crate::ApiError::from(error).into_response(),
    }
    match app
        .store
        .models_repository()
        .request_model_probe(target, &requester, crate::now())
        .await
    {
        Ok(()) => Json(serde_json::json!({"requested": true})).into_response(),
        Err(error) => crate::ApiError::from(error).into_response(),
    }
}
/// The signed-in user's storage use and tier limit.
async fn storage(Extension(app): Extension<App>) -> Response {
    crate::api::uploads::storage_status(&app)
        .await
        .into_response()
}
async fn upload(
    Extension(app): Extension<App>,
    Path(sid): Path<String>,
    request: axum::extract::Request,
) -> Response {
    let app = match session_app(app, &sid).await {
        Ok(app) => app,
        Err(error) => return error.into_response(),
    };
    if let Err(error) = crate::chat_config::require(&app, Action::Attach).await {
        return error.into_response();
    }
    let body = match crate::api::uploads::request_body(&app, &sid, request).await {
        Ok(body) => body,
        Err(error) => return error.into_response(),
    };
    crate::upload(State(app), Path(sid), Json(body))
        .await
        .into_response()
}
path_arg!(upload_delete => upload_delete, (String,String));
path_arg!(upload_content => upload_content, (String,String));
path_arg!(upload_describe => upload_describe, (String,String));
path_arg!(memory_list => memory_list, String);
path_json!(memory_save => memory_save, String, Value);
path_arg!(memory_delete => memory_delete, (String, String));
path_arg!(source_review => source_review, String);

async fn state_inspect(
    Extension(app): Extension<App>,
    Path(id): Path<String>,
    Query(args): Query<InspectArgs>,
) -> Response {
    let app = match session_app(app, &id).await {
        Ok(app) => app,
        Err(error) => return error.into_response(),
    };
    if let Err(error) = guard_owner(&app) {
        return error.into_response();
    }
    crate::state_inspect_api(State(app), Path(id), Query(args))
        .await
        .into_response()
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ActivityArgs {
    after: Option<i64>,
    /// `summary` returns group counts without events.
    view: Option<String>,
    /// Comma-separated boundary message ids (summary view only).
    boundaries: Option<String>,
    /// `errors=1` returns only tool results that did not succeed (full view only).
    errors: Option<u8>,
}
async fn activity(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Query(args): Query<ActivityArgs>,
) -> Response {
    let result: Result<_, crate::ApiError> = async {
        crate::phase3_api::administrator(&app, &identity).await?;
        let app = session_app(app, &id).await?;
        guard_owner(&app)?;
        let after = args.after.unwrap_or(0);
        if after < 0 {
            return Err(crate::bad("Invalid activity cursor"));
        }
        let data = match args.view.as_deref() {
            None => {
                app.store
                    .private_activity(&id, after, args.errors == Some(1))
                    .await?
            }
            Some("summary") => {
                let boundaries = args.boundaries.as_deref().map(|list| {
                    list.split(',')
                        .filter(|item| !item.is_empty())
                        .map(str::to_owned)
                        .collect::<Vec<_>>()
                });
                if boundaries.as_ref().is_some_and(|list| {
                    list.len() > 200 || list.iter().any(|item| item.len() > 256)
                }) {
                    return Err(crate::bad("Too many activity boundaries"));
                }
                app.store
                    .private_activity_summary(&id, after, boundaries.as_deref())
                    .await?
            }
            Some(_) => return Err(crate::bad("Unknown activity view")),
        };
        crate::phase3_api::administrator(&app, &identity).await?;
        session_app(app, &id).await?;
        Ok(([("cache-control", "no-store")], Json(data)))
    }
    .await;
    result.into_response()
}
// Private interactions are available only to an administrator who still owns
// the selected session and can access its agent. A run ID alone grants nothing.
async fn context_snapshot(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Path((sid, rid, attempt)): Path<(String, String, String)>,
) -> Response {
    let result: Result<_, crate::ApiError> = async {
        crate::phase3_api::administrator(&app, &identity).await?;
        let scoped = session_app(app.clone(), &sid).await?;
        guard_owner(&scoped)?;
        if scoped.store.current_user_id() != "admin" {
            return Err(crate::ApiError(
                axum::http::StatusCode::FORBIDDEN,
                "Fixed admin account required".into(),
            ));
        }
        let run = scoped.run_fields(&rid).await.map_err(|_| {
            crate::ApiError(axum::http::StatusCode::NOT_FOUND, "Run not found".into())
        })?;
        if run["session_id"] != sid {
            return Err(crate::ApiError(
                axum::http::StatusCode::NOT_FOUND,
                "Run not found".into(),
            ));
        }
        let data = crate::diagnostics::context(&scoped.store, &sid, &rid, &attempt).await?;
        crate::phase3_api::administrator(&app, &identity).await?;
        session_app(app, &sid).await?;
        Ok(([("cache-control", "no-store")], Json(data)))
    }
    .await;
    result.into_response()
}
async fn run_logs(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Path((sid, rid)): Path<(String, String)>,
    Query(args): Query<ActivityArgs>,
) -> Response {
    let result: Result<_, crate::ApiError> = async {
        crate::phase3_api::administrator(&app, &identity).await?;
        let scoped = session_app(app.clone(), &sid).await?;
        guard_owner(&scoped)?;
        if args.after.unwrap_or(0) < 0 {
            return Err(crate::bad("Invalid activity cursor"));
        }
        let run = scoped.run_fields(&rid).await.map_err(|_| {
            crate::ApiError(axum::http::StatusCode::NOT_FOUND, "Run not found".into())
        })?;
        if run["session_id"] != sid {
            return Err(crate::ApiError(
                axum::http::StatusCode::NOT_FOUND,
                "Run not found".into(),
            ));
        }
        let data = scoped
            .store
            .private_run_activity(&sid, &rid, args.after.unwrap_or(0))
            .await?;
        crate::phase3_api::administrator(&app, &identity).await?;
        session_app(app, &sid).await?;
        Ok(([("cache-control", "no-store")], Json(data)))
    }
    .await;
    result.into_response()
}
async fn events(
    Extension(app): Extension<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Extension(auth_doc): Extension<Value>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let app = match session_app(app, &id).await {
        Ok(app) => app,
        Err(error) => return error.into_response(),
    };
    crate::events(
        State(app),
        Path(id),
        headers,
        Extension(auth_doc),
        Query(params),
    )
    .await
    .into_response()
}
// Resolve caller-owned session and live agent access before queue mutation.
async fn followup_delivery(
    Extension(app): Extension<App>,
    Path((sid, mid)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Response {
    let app = match session_app(app, &sid).await {
        Ok(app) => app,
        Err(error) => return error.into_response(),
    };
    if let Err(error) = guard_owner(&app) {
        return error.into_response();
    }
    crate::api::followup_queue::delivery(State(app), Path((sid, mid)), Json(body))
        .await
        .into_response()
}
async fn followup_resume(
    Extension(app): Extension<App>,
    Path(sid): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let app = match session_app(app, &sid).await {
        Ok(app) => app,
        Err(error) => return error.into_response(),
    };
    if let Err(error) = guard_owner(&app) {
        return error.into_response();
    }
    crate::api::followup_queue::resume(State(app), Path(sid), Json(body))
        .await
        .into_response()
}
async fn command(
    Extension(app): Extension<App>,
    Path((id, action)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Response {
    let app = match run_app(app.clone(), &id).await {
        Ok(app) => app,
        // No run yet: a cancel may be for a message still held for review, whose run would take this id.
        Err(error) if action == "cancel" && error.0 == axum::http::StatusCode::NOT_FOUND => {
            match crate::manager::cancel_held(&app, &id).await {
                Ok(Some(done)) => return Json(done).into_response(),
                // Accepted meanwhile: its run exists now, so it is stopped like any other.
                Ok(None) => match run_app(app, &id).await {
                    Ok(app) => app,
                    Err(error) => return error.into_response(),
                },
                Err(error) => return error.into_response(),
            }
        }
        Err(error) => return error.into_response(),
    };
    crate::command(State(app), Path((id, action)), Json(body))
        .await
        .into_response()
}
async fn approval(
    Extension(app): Extension<App>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    if let Err(error) = app.person_only() {
        return error.into_response();
    }
    let actor = crate::shared_chat::actor(&app).to_owned();
    let mut candidates = vec![app.clone()];
    match app.store.shared_sessions_for(&actor).await {
        Ok(entries) => {
            for entry in entries {
                if let Some(owner) = entry["owner_id"].as_str() {
                    if let Ok(store) = app.store.for_user(owner).await {
                        let mut next = app.clone();
                        next.store = store;
                        next.chat_actor = Some(actor.clone());
                        candidates.push(next);
                    }
                }
            }
        }
        Err(error) => return crate::ApiError::from(error).into_response(),
    }
    for candidate in candidates {
        let Ok(runs) = candidate
            .store
            .runs_with_status(&["waiting_approval"])
            .await
        else {
            continue;
        };
        for run in runs {
            if run["pending"]["id"] != id {
                continue;
            }
            if !crate::shared_projection::may_decide(&candidate) {
                return crate::ApiError(
                    axum::http::StatusCode::FORBIDDEN,
                    crate::shared_projection::OWNER_DECIDES.into(),
                )
                .into_response();
            }
            let Some(rid) = run["id"].as_str() else {
                continue;
            };
            let scoped = match run_app(candidate.clone(), rid).await {
                Ok(app) => app,
                Err(error) => return error.into_response(),
            };
            // The broker steward hears about decisions only in administrator builds.
            #[cfg(feature = "administrator")]
            let socket = scoped.build_socket.clone();
            #[cfg(feature = "administrator")]
            let decision = webagent_administration::steward::decision(&body).to_owned();
            let response = crate::approval(State(scoped), Path(id), Json(body))
                .await
                .into_response();
            #[cfg(feature = "administrator")]
            if response.status().is_success() {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |since| since.as_secs());
                let detail = webagent_administration::steward::approval_decided(
                    &run["pending"],
                    &decision,
                    &actor,
                    now,
                );
                let sid = run["session_id"].as_str().unwrap_or_default();
                crate::tools::administrator::steward_event(
                    &socket,
                    &actor,
                    sid,
                    "approval_decided",
                    detail,
                );
            }
            return response;
        }
    }
    crate::ApiError(
        axum::http::StatusCode::NOT_FOUND,
        "Approval not found".into(),
    )
    .into_response()
}

// Only caller-owned run summaries; never provider credentials or admin policy.
async fn user_status(
    Extension(app): Extension<App>,
    identity: Option<Extension<Value>>,
) -> crate::Api {
    // Live runs and runs needing a recovery decision; old stopped or paused runs stay in
    // their conversations only.
    let mut runs = app
        .store
        .runs_with_status(&webagent_engine::repository::STATUS_VIEW_RUNS)
        .await?;
    runs.extend(app.store.recent_runs(None).await?);
    if let Some(agent) = identity.as_ref().and_then(|v| v.0["_embed_agent"].as_str()) {
        runs.retain(|r| r["agent_id"].as_str().unwrap_or("shared_default") == agent);
    }
    let mut runs = crate::public_runs(&app, runs).await?;
    // A list over every chat checks no level, so it carries no costs, models or context figures.
    for run in &mut runs {
        webagent_chat::controls::Held::default().strip_run(run);
    }
    Ok(Json(
        serde_json::json!({"shutoff":app.shutoff().await?,"runs":runs}),
    ))
}

/// The Plan panel's billing routes (Unix server builds; none elsewhere).
fn billing_routes(router: Router<App>) -> Router<App> {
    #[cfg(all(unix, feature = "server-bins"))]
    return router.merge(crate::billing::router());
    #[cfg(not(all(unix, feature = "server-bins")))]
    router
}
pub(crate) fn router() -> Router<App> {
    billing_routes(Router::new())
        .merge(crate::owner_dashboard::router())
        .merge(webagent_app_access::guest_archive::router())
        .route(
            "/models/agents/{id}/main-chat",
            get(crate::main_chat::agent_read).put(crate::main_chat::agent_configure),
        )
        .route(
            "/models/agents/{id}/main-chat/open",
            post(crate::main_chat::agent_open),
        )
        .route(
            "/models/agents/{id}/main-notes",
            get(crate::main_chat::agent_read).post(crate::main_chat::agent_write),
        )
        .route(
            "/models/agents/{agent}/main-notes/proposals/{id}",
            post(crate::main_chat::agent_decide),
        )
        .route(
            "/models/agents/{agent}/main-notes/topics/{id}/delete",
            post(crate::main_chat::agent_delete_topic),
        )
        .route("/user/status", get(user_status))
        .route("/sessions", get(sessions).post(create_session))
        .route("/designer", get(crate::api::designer::status))
        // The Chat designer page's own documents and pictures, for anyone who manages the agent; the
        // handlers refuse the model documents to everyone but an administrator (`chat_config::managed`).
        .route(
            "/agents/{id}/chat-config/{document}",
            get(crate::chat_config::get)
                .patch(crate::chat_config::patch)
                .delete(crate::chat_config::reset),
        )
        .route(
            "/agents/{id}/chat-images",
            get(crate::chat_images::list)
                .post(crate::chat_images::add)
                .layer(axum::extract::DefaultBodyLimit::max(
                    webagent_webapp::chat_images::BODY_LIMIT,
                )),
        )
        .route(
            "/agents/{id}/chat-images/{image}",
            axum::routing::delete(crate::chat_images::remove),
        )
        .route("/designer/sessions", post(crate::api::designer::create))
        .route("/storage", get(storage))
        .route("/storage/cleanup", post(storage_cleanup))
        .route("/storage/sessions", get(storage_sessions))
        .route(
            "/storage/cleanup-policy",
            get(storage_policy).put(storage_policy_put),
        )
        .route("/notices", get(notices))
        .route("/notices/read", post(notices_read))
        .route("/notices/check", post(notices_check))
        .route("/storage/compact", post(storage_compact))
        .route("/sessions/search", get(session_search))
        .route("/sessions/stats", get(session_statistics))
        .route("/sessions/group", post(session_group_change))
        .route("/sessions/{sid}/runs/{rid}/diagnostics", get(diagnostics))
        .route(
            "/sessions/{sid}/runs/{rid}/diagnostics/context/{attempt_id}",
            get(context_snapshot),
        )
        .route("/sessions/{sid}/runs/{rid}/progress", get(progress))
        .route("/sessions/{sid}/issues", get(issues))
        .route("/sessions/{sid}/tasks", get(tasks_read).post(tasks_write))
        .route("/sessions/{sid}/tracker", get(issues_read))
        .route(
            "/sessions/{sid}/issue-reports/{id}",
            post(issue_report_answer),
        )
        .route("/sessions/{sid}/runs/{rid}/report", post(run_report))
        .route("/sessions/{sid}/actions", get(actions_read))
        .route(
            "/sessions/{sid}/actions/{id}/resolve",
            post(actions_resolve),
        )
        .route("/actions", get(actions_all))
        .route("/actions/{id}/resolve", post(actions_resolve_own))
        .route("/sessions/{sid}/build-tasks", get(build_tasks_list))
        .route("/sessions/{sid}/build-tasks/clear", post(build_tasks_clear))
        .route(
            "/sessions/{sid}/build-tasks/{task_id}",
            get(build_task_detail),
        )
        .route(
            "/sessions/{sid}/build-tasks/{task_id}/clear",
            post(build_task_clear),
        )
        .route(
            "/sessions/{sid}/build-tasks/{task_id}/cancel",
            post(build_task_cancel),
        )
        .route(
            "/sessions/{sid}/build-tasks/{task_id}/audit-rerun",
            post(build_task_audit_rerun),
        )
        .route(
            "/sessions/{sid}/build-tasks/{task_id}/jobs/{job_id}/stop",
            post(build_job_stop),
        )
        .route("/sessions/{sid}/runs/{rid}/logs", get(run_logs))
        .route(
            "/sessions/{sid}/background-tasks/{task_id}",
            get(background_task_metadata),
        )
        .route(
            "/sessions/{id}",
            get(snapshot).patch(session_patch).delete(session_delete),
        )
        .route(
            "/sessions/{id}/callback",
            get(callback_read).delete(callback_delete),
        )
        .route("/sessions/{id}/archive", post(session_archive))
        .route("/sessions/{id}/unarchive", post(session_unarchive))
        .route("/sessions/{id}/undo", post(session_undo))
        .route("/sessions/{id}/fork", post(session_fork))
        .route("/sessions/{id}/controls", get(chat_controls))
        .route("/sessions/{id}/usage", get(chat_usage))
        .route("/sessions/{id}/model", axum::routing::put(chat_model))
        .route("/sessions/{id}/mode", get(mode_get).put(mode_set))
        .route("/sessions/{id}/browser", axum::routing::put(browser_set))
        .route("/sessions/{id}/visit", post(visit))
        .route("/sessions/{id}/first-message", get(first_message))
        .route("/sessions/{id}/tree", get(session_tree))
        .route("/sessions/{id}/audit-launches", get(session_audit_launches))
        .route("/sessions/{id}/messaging-routes", get(messaging_routes))
        .route(
            "/sessions/{id}/messaging-routes/{target}",
            post(messaging_route_revoke),
        )
        .route("/sessions/{id}/abilities", get(abilities))
        .route(
            "/sessions/{id}/abilities/{ability_id}",
            axum::routing::put(ability_set),
        )
        .route("/sessions/{id}/state-inspect", get(state_inspect))
        .route("/sessions/{id}/source-review", get(source_review))
        .route(
            "/messages",
            post(direct_message).layer(axum::extract::DefaultBodyLimit::max(2 * 1024 * 1024)),
        )
        .route(
            "/sessions/{id}/messages",
            post(send).layer(axum::extract::DefaultBodyLimit::max(2 * 1024 * 1024)),
        )
        .route(
            "/sessions/{id}/messages/{mid}/delivery",
            axum::routing::patch(followup_delivery),
        )
        .route("/sessions/{id}/queue/resume", post(followup_resume))
        .route("/sessions/{id}/background", get(session_background))
        .route("/sessions/{id}/stop", post(session_stop))
        .route(
            "/sessions/{id}/components/{cid}/dismiss",
            post(component_dismiss),
        )
        .route(
            "/sessions/{id}/components/{cid}/answer",
            post(component_answer),
        )
        .route("/sessions/{id}/compact", post(session_compact))
        .route(
            "/sessions/{id}/runs/{run}/context-remedy",
            post(context_remedy_decision),
        )
        .route("/sessions/{id}/voice/capabilities", get(voice_capabilities))
        .route(
            "/sessions/{id}/voice/reply",
            post(voice_reply).layer(axum::middleware::from_fn(crate::api::media_lane::limit)),
        )
        .route("/voice/samples/{voice}", get(voice_sample))
        .route(
            "/sessions/{id}/voice/audio",
            post(voice_audio)
                .layer(axum::extract::DefaultBodyLimit::max(256 * 1024))
                .layer(axum::middleware::from_fn(crate::api::media_lane::limit)),
        )
        .route(
            "/sessions/{id}/attachments",
            post(upload).layer(axum::middleware::from_fn(crate::api::media_lane::limit)),
        )
        .route(
            "/sessions/{id}/attachments/{aid}",
            get(attachment)
                .layer(axum::middleware::from_fn(
                    crate::api::media_lane::limit_reads,
                ))
                .delete(upload_delete)
                .layer(axum::middleware::from_fn(crate::api::media_lane::limit)),
        )
        .route(
            "/sessions/{id}/attachments/{aid}/content",
            get(upload_content).layer(axum::middleware::from_fn(
                crate::api::media_lane::limit_reads,
            )),
        )
        .route(
            "/sessions/{id}/attachments/{aid}/describe",
            post(upload_describe).layer(axum::middleware::from_fn(crate::api::media_lane::limit)),
        )
        .route(
            "/sessions/{id}/memories",
            get(memory_list).post(memory_save),
        )
        .route(
            "/sessions/{id}/memories/{mid}",
            axum::routing::delete(memory_delete),
        )
        .route("/sessions/{id}/events", get(events))
        .route("/sessions/{id}/activity", get(activity))
        .route("/runs/{id}/{action}", post(command))
        .route("/approvals/{id}/decision", post(approval))
}
async fn session_background(Extension(app): Extension<App>, Path(sid): Path<String>) -> Response {
    let app = match session_app(app, &sid).await {
        Ok(app) => app,
        Err(e) => return e.into_response(),
    };
    // What runs on the owner's behalf is the owner's to see.
    if crate::shared_chat::actor(&app) != app.store.current_user_id() {
        return Json(serde_json::json!({"count":0,"processes":[]})).into_response();
    }
    crate::api::session_stop::background(State(app), Path(sid))
        .await
        .into_response()
}
/// Total stop ends the owner's builds and automations, so it stays owner-only.
async fn session_stop(
    Extension(app): Extension<App>,
    Path(sid): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let app = match session_app(app, &sid).await {
        Ok(app) => app,
        Err(e) => return e.into_response(),
    };
    if let Err(e) = guard_owner(&app) {
        return e.into_response();
    }
    crate::api::session_stop::stop(State(app), Path(sid), Json(body))
        .await
        .into_response()
}
/// Records the dismissal of a reply panel, by whoever may answer it. After a form the agent goes on by itself; for another panel it
/// reads a note with its next message.
async fn component_dismiss(
    Extension(app): Extension<App>,
    Path((sid, cid)): Path<(String, String)>,
    Json(body): Json<serde_json::Value>,
) -> Response {
    if let Err(error) = app.person_only() {
        return error.into_response();
    }
    let app = match session_app(app, &sid).await {
        Ok(app) => app,
        Err(e) => return e.into_response(),
    };
    if !body["answer"].is_null() {
        return crate::ApiError(
            axum::http::StatusCode::BAD_REQUEST,
            "Answer panels through their answer endpoint".into(),
        )
        .into_response();
    }
    let title = match app.store.base_component(&sid, &cid).await {
        Ok(Some(panel)) => {
            if let Err(error) = crate::api::panel_answer::allow_answer(&app, &panel).await {
                return error.into_response();
            }
            panel["artifact"]["title"]
                .as_str()
                .unwrap_or("a panel")
                .to_owned()
        }
        Ok(None) => return Json(serde_json::json!({"dismissed":false})).into_response(),
        Err(error) => {
            return crate::ApiError(axum::http::StatusCode::BAD_REQUEST, error.to_string())
                .into_response()
        }
    };
    let note = format!("[The user dismissed your panel \"{title}\" without answering.]");
    match app
        .store
        .base_component_settle(&sid, &cid, &serde_json::Value::Null, &note)
        .await
    {
        Ok(removed) => {
            crate::wake::notify(&app).await;
            Json(serde_json::json!({"dismissed":removed})).into_response()
        }
        Err(error) => {
            crate::ApiError(axum::http::StatusCode::BAD_REQUEST, error.to_string()).into_response()
        }
    }
}
/// The user's answer to a reply panel, admitted as their message; the same people as above.
async fn component_answer(
    Extension(app): Extension<App>,
    Path((sid, cid)): Path<(String, String)>,
    Json(body): Json<serde_json::Value>,
) -> Response {
    if let Err(error) = app.person_only() {
        return error.into_response();
    }
    let app = match session_app(app, &sid).await {
        Ok(app) => app,
        Err(e) => return e.into_response(),
    };
    crate::api::message_admission::secret_response(
        crate::api::panel_answer::answer(app, sid, cid, body).await,
    )
}
/// An agent operator approves or denies raising the agent's compaction trigger after a
/// context error; read access to the conversation suffices, operator authority is checked.
async fn context_remedy_decision(
    Extension(app): Extension<App>,
    Path((sid, rid)): Path<(String, String)>,
    Json(body): Json<serde_json::Value>,
) -> Response {
    let app = match session_app(app, &sid).await {
        Ok(app) => app,
        Err(e) => return e.into_response(),
    };
    if let Err(error) = require_seen_run(&app, &rid).await {
        return error.into_response();
    }
    crate::api::context_remedy::decide(app, sid, rid, body)
        .await
        .into_response()
}
/// `/compact [focus]`: fold earlier context now; the owner only, whose saved context it folds.
async fn session_compact(
    Extension(app): Extension<App>,
    Path(sid): Path<String>,
    Json(body): Json<serde_json::Value>,
) -> Response {
    let app = match session_app(app, &sid).await {
        Ok(app) => app,
        Err(e) => return e.into_response(),
    };
    // The owner's saved context is folded, so only the owner may ask for it.
    if let Err(e) = guard_owner(&app) {
        return e.into_response();
    }
    if let Err(error) = crate::chat_config::require(&app, Action::Context).await {
        return error.into_response();
    }
    crate::api::panel_answer::compact(app, sid, body)
        .await
        .into_response()
}
async fn callback_read(Extension(app): Extension<App>, Path(id): Path<String>) -> Response {
    let app = match session_app(app, &id).await {
        Ok(app) => app,
        Err(error) => return error.into_response(),
    };
    if let Err(error) = guard_owner(&app) {
        return error.into_response();
    }
    crate::api::notifications::session_callbacks::get_session(app, id)
        .await
        .into_response()
}
async fn callback_delete(Extension(app): Extension<App>, Path(id): Path<String>) -> Response {
    let app = match session_app(app, &id).await {
        Ok(app) => app,
        Err(error) => return error.into_response(),
    };
    if let Err(error) = guard_owner(&app) {
        return error.into_response();
    }
    crate::api::notifications::session_callbacks::delete_session(app, id)
        .await
        .into_response()
}
async fn messaging_routes(Extension(app): Extension<App>, Path(sid): Path<String>) -> Response {
    let app = match session_app(app, &sid).await {
        Ok(app) => app,
        Err(e) => return e.into_response(),
    };
    if let Err(e) = guard_owner(&app) {
        return e.into_response();
    }
    crate::api::session_messaging::list(State(app), Path(sid))
        .await
        .into_response()
}
async fn messaging_route_revoke(
    Extension(app): Extension<App>,
    Path((sid, target)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Response {
    let app = match session_app(app, &sid).await {
        Ok(app) => app,
        Err(e) => return e.into_response(),
    };
    if let Err(e) = guard_owner(&app) {
        return e.into_response();
    }
    crate::api::session_messaging::revoke(State(app), Path((sid, target)), Json(body))
        .await
        .into_response()
}
pub(crate) fn messaging_router() -> Router<App> {
    Router::new()
        .route("/sessions", post(create_session))
        .route("/sessions/{id}", get(snapshot))
        .route(
            "/sessions/{id}/messages",
            post(send).layer(axum::extract::DefaultBodyLimit::max(2 * 1024 * 1024)),
        )
}

#[cfg(test)]
mod session_access_error_tests {
    use super::*;

    /// Capacity refusals while resolving a chat are the retryable 503, not "not found"; access
    /// refusals and everything else keep their answers.
    #[test]
    fn capacity_refusals_resolving_a_chat_are_retryable_not_not_found() {
        let busy = session_access_error(anyhow::Error::new(webagent_storage::pool::Busy));
        assert_eq!(busy.0, axum::http::StatusCode::SERVICE_UNAVAILABLE);
        let no_thread = session_access_error(
            anyhow::Error::new(std::io::Error::from_raw_os_error(11)).context("open account"),
        );
        assert_eq!(no_thread.0, axum::http::StatusCode::SERVICE_UNAVAILABLE);
        let missing = session_access_error(anyhow::anyhow!("Session not found"));
        assert_eq!(missing.0, axum::http::StatusCode::NOT_FOUND);
        let other = session_access_error(anyhow::Error::new(sqlx::Error::RowNotFound));
        assert_eq!(other.0, axum::http::StatusCode::NOT_FOUND);
    }
}

#[cfg(test)]
mod embed_identity_compatibility_tests {
    use super::*;
    use axum::{body::Body, extract::Request, http::StatusCode};
    use tower::ServiceExt;
    #[tokio::test]
    async fn machine_chat_handlers_allow_absent_browser_identity() {
        let (_root, mut app) = crate::runtime_tests::fixture().await;
        let token = "fixture-machine-messaging-token-0123456789";
        app.message_api_token_hash = crate::api::message_api_token_hash(token).unwrap();
        // Exercise the shared handlers beneath the machine middleware, which
        // intentionally supplies caller App without a browser identity document.
        let route = Router::new()
            .route("/sessions", get(sessions))
            .route("/sessions/search", get(session_search))
            .route("/user/status", get(user_status))
            .route_layer(axum::middleware::from_fn_with_state(
                app.clone(),
                crate::api::message_api_auth,
            ))
            .with_state(app);
        for uri in ["/sessions", "/sessions/search?q=needle", "/user/status"] {
            let request = Request::builder()
                .uri(uri)
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap();
            assert_eq!(
                route.clone().oneshot(request).await.unwrap().status(),
                StatusCode::OK
            );
        }
    }
}

#[cfg(test)]
mod session_statistics_tests {
    use super::*;
    use axum::{body::Body, extract::Request, http::StatusCode};
    use tower::ServiceExt;
    use webagent_engine::ports::ChatEffects;
    #[tokio::test]
    async fn statistics_require_browser_auth_and_validate_bounds() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let router = crate::router(app.clone());
        let request = |uri: &str, cookie: Option<&str>| {
            let mut builder = Request::builder().uri(uri);
            if let Some(cookie) = cookie {
                builder = builder.header("cookie", cookie);
            }
            builder.body(Body::empty()).unwrap()
        };
        assert_eq!(
            router
                .clone()
                .oneshot(request("/api/v3/sessions/stats", None))
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        let token = crate::runtime_tests::new_cookie();
        app.store.put_account_doc(&format!("auth:{}",crate::digest(&serde_json::json!(token))),
            &serde_json::json!({"csrf":"fixture","expires":crate::now()+3600,"generation":"fixture-generation"})).await.unwrap();
        let cookie = format!("v3_session={token}");
        for uri in [
            "/api/v3/sessions/stats?status=bad",
            "/api/v3/sessions/stats?limit=101",
            "/api/v3/sessions/stats?limit=0",
            "/api/v3/sessions/stats?user_id=other",
        ] {
            assert_eq!(
                router
                    .clone()
                    .oneshot(request(uri, Some(&cookie)))
                    .await
                    .unwrap()
                    .status(),
                StatusCode::BAD_REQUEST,
                "{uri}"
            );
        }
        let user = app.store.for_user("admin").await.unwrap();
        user.put(
            "session:mine",
            &serde_json::json!({"id":"mine","title":"Mine","agent_id":"shared_default"}),
        )
        .await
        .unwrap();
        let mut tx = user.pool.begin().await.unwrap();
        user.insert_chat(
            &mut tx,
            "mine",
            "fixture",
            "user",
            &serde_json::json!("hello"),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        user.put(
            "session:revoked",
            &serde_json::json!({"id":"revoked","title":"Hidden","agent_id":"unavailable-agent"}),
        )
        .await
        .unwrap();
        let response = router
            .oneshot(request("/api/v3/sessions/stats?limit=100", Some(&cookie)))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let result: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(result["sessions"].as_array().unwrap().len(), 1);
        assert_eq!(result["sessions"][0]["id"], "mine");
        assert_eq!(result["sessions"][0]["message_count"], 1);
        assert!(result["sessions"][0]["usage"].is_null());
    }
}

#[cfg(test)]
mod person_only_tests {
    use super::*;
    use crate::access::identity::{CredentialKind, Identity, PERSON_ONLY};
    use serde_json::json;
    use std::sync::Arc;
    use webagent_accounts_host::AccountsStore;

    async fn refused(response: Response) -> bool {
        let forbidden = response.status() == axum::http::StatusCode::FORBIDDEN;
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        forbidden && String::from_utf8_lossy(&body).contains(PERSON_ONLY)
    }

    /// An outside agent acting for a person is refused wherever the app asks the person;
    /// the person's own sign-in gets past that check in the same calls.
    #[tokio::test]
    async fn an_outside_agent_cannot_act_in_the_persons_place() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let account = app.store.account_by_id("admin").await.unwrap().unwrap();
        let principal = crate::access::Principal::from_account(&account).unwrap();
        for kind in [CredentialKind::OutsideAgent, CredentialKind::Person] {
            let outside = kind == CredentialKind::OutsideAgent;
            let mut caller = app.clone();
            caller.identity = Some(Arc::new(Identity {
                principal: principal.clone(),
                username: "admin".into(),
                generation: "g".into(),
                auth_epoch: None,
                kind,
                credential_key: "connection".into(),
                credential_record: Vec::new(),
                agent_id: Some("shared_default".into()),
            }));
            let doc = Extension(json!({"_user_id":"admin","_credential":kind.name()}));
            let app = || Extension(caller.clone());
            let state = || crate::State(caller.clone());
            let sid = crate::uuid();
            let request = "a".repeat(64);
            let site = json!({"session":sid,"request_id":request,"decision":"allow"});
            let body = json!({"request_id":request,"expected_revision":0,"value":"fixture"});
            let name = || Path((sid.clone(), "KEY".to_owned()));
            let part = || Path((sid.clone(), "component-1".to_owned()));
            use crate::api::git_hosts;
            use crate::tools::core_vault as vault;
            let answers = [
                approval(
                    app(),
                    Path("a1".into()),
                    Json(json!({"decision":"approve"})),
                )
                .await,
                component_answer(app(), part(), Json(json!({"answer":{}}))).await,
                component_dismiss(app(), part(), Json(json!({"answer":null}))).await,
                vault::save(state(), doc.clone(), name(), typed(&body))
                    .await
                    .into_response(),
                vault::dismiss(
                    state(),
                    doc.clone(),
                    name(),
                    typed(&json!({"request_id":request})),
                )
                .await
                .into_response(),
                git_hosts::save_token(
                    state(),
                    doc.clone(),
                    Path("GITHUB_TOKEN".into()),
                    typed(&json!({"value":""})),
                )
                .await
                .into_response(),
                git_hosts::dismiss(
                    state(),
                    doc.clone(),
                    typed(&json!({"session":sid,"request_id":request})),
                )
                .await
                .into_response(),
                crate::browser::decide_site(state(), doc.clone(), typed(&site))
                    .await
                    .into_response(),
                crate::browser::allow_consent(app(), Path("c1".into()))
                    .await
                    .into_response(),
            ];
            for (index, answer) in answers.into_iter().enumerate() {
                assert_eq!(refused(answer).await, outside, "{kind:?}, call {index}");
            }
        }
    }

    fn typed<T: serde::de::DeserializeOwned>(body: &Value) -> Json<T> {
        Json(serde_json::from_value(body.clone()).unwrap())
    }
}

#[cfg(test)]
mod staff_outside_tests {
    use serde_json::json;
    use tower::ServiceExt;
    use webagent_access_host_storage::AccessRepositoryStore;
    use webagent_accounts_host::AccountsStore;
    use webagent_chat_host_storage::SharedChatStore;
    #[tokio::test]
    async fn staff_who_did_not_join_change_nothing() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let account = app
            .store
            .create_user_account("staff-outside-owner", "fixture-password-hash")
            .await
            .unwrap();
        let owner = account["user_id"].as_str().unwrap();
        app.store
            .update_account_access(owner, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        let storage = app.store.for_user(owner).await.unwrap();
        storage.put("session:staff-outside",&json!({"id":"staff-outside","agent_id":"shared_default","status":"active","conversation_privacy":"operator_reviewable"})).await.unwrap();
        app.store
            .register_shared_session(owner, "staff-outside", "shared_default")
            .await
            .unwrap();
        let token = crate::runtime_tests::new_cookie();
        app.store.put_account_doc(&format!("auth:{}",crate::digest(&json!(token))),&json!({"csrf":"fixture","expires":crate::now()+3600,"generation":"fixture-generation"})).await.unwrap();
        let router = crate::router(app);
        for (method, suffix) in [
            ("DELETE", "memories/missing"),
            ("DELETE", "attachments/missing"),
            ("POST", "attachments/missing/describe"),
        ] {
            let request = axum::http::Request::builder()
                .method(method)
                .uri(format!("/api/v3/sessions/staff-outside/{suffix}"))
                .header("cookie", format!("v3_session={token}"))
                .header("x-csrf-token", "fixture")
                .header("content-type", "application/json")
                .body(axum::body::Body::from("{}"))
                .unwrap();
            assert_eq!(
                router.clone().oneshot(request).await.unwrap().status(),
                axum::http::StatusCode::NOT_FOUND,
                "{suffix}"
            );
        }
    }
}

#[cfg(test)]
mod followup_route_tests {
    use super::*;
    use axum::{body::Body, extract::Request, http::StatusCode};
    use serde_json::json;
    use tower::ServiceExt;
    use webagent_accounts_host::AccountsStore;

    #[tokio::test]
    async fn active_followup_route_requires_auth_csrf_and_never_enters_context_before_delivery() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        crate::runtime_tests::queued(&app, &sid).await;
        let token = crate::runtime_tests::new_cookie();
        app.store.put_account_doc(&format!("auth:{}", crate::digest(&json!(token))),
            &json!({"csrf":"fixture","expires":crate::now()+3600,"generation":"fixture-generation"})).await.unwrap();
        let uri = format!("/api/v3/sessions/{sid}/messages");
        let body = json!({"text":"pending followup must remain outside model history","client_message_id":crate::uuid()});
        let req = |cookie: bool, csrf: bool| {
            let mut request = Request::builder()
                .method("POST")
                .uri(&uri)
                .header("content-type", "application/json");
            if cookie {
                request = request.header("cookie", format!("v3_session={token}"));
            }
            if csrf {
                request = request.header("x-csrf-token", "fixture");
            }
            request.body(Body::from(body.to_string())).unwrap()
        };
        assert_eq!(
            crate::router(app.clone())
                .oneshot(req(false, false))
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            crate::router(app.clone())
                .oneshot(req(true, false))
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            crate::router(app.clone())
                .oneshot(req(true, true))
                .await
                .unwrap()
                .status(),
            StatusCode::ACCEPTED
        );
        assert_eq!(
            crate::router(app.clone())
                .oneshot(req(true, true))
                .await
                .unwrap()
                .status(),
            StatusCode::ACCEPTED
        );
        let queue = app.store.followup_queue(&sid).await.unwrap();
        assert_eq!(queue["entries"].as_array().unwrap().len(), 1);
        let (chat, _) = app.store.chat_snapshot(&sid).await.unwrap();
        assert_eq!(chat.len(), 2);
        assert!(!app
            .store
            .context(&sid)
            .await
            .unwrap()
            .iter()
            .any(|item| item["content"] == body["text"]));
    }

    #[tokio::test]
    async fn delivery_control_cannot_cross_sessions_or_user_planes() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        crate::runtime_tests::queued(&app, &sid).await;
        let (_, Json(sent)) = crate::send(
            State(app.clone()),
            Path(sid.clone()),
            Json(json!({"text":"private queued message","client_message_id":crate::uuid()})),
        )
        .await
        .unwrap();
        let mid = sent["submission_id"].as_str().unwrap().to_owned();
        let other = crate::runtime_tests::conversation(&app).await;
        let body =
            json!({"expected_revision":0,"client_request_id":crate::uuid(),"choice":"cancel"});
        assert_eq!(
            followup_delivery(
                Extension(app.clone()),
                Path((other, mid.clone())),
                Json(body.clone())
            )
            .await
            .status(),
            StatusCode::NOT_FOUND
        );
        let mut foreign = app.clone();
        let mut account = app.store.account_by_id("admin").await.unwrap().unwrap();
        account["user_id"] = json!("foreign_fixture");
        account["username"] = json!("foreign_fixture");
        sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES('foreign_fixture','foreign_fixture',?)")
            .bind(app.store.seal_account(&account).unwrap()).execute(&app.store.accounts_pool).await.unwrap();
        foreign.store = app.store.for_user("foreign_fixture").await.unwrap();
        assert_eq!(
            followup_delivery(Extension(foreign), Path((sid.clone(), mid)), Json(body))
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            app.store.followup_queue(&sid).await.unwrap()["entries"][0]["status"],
            "pending"
        );
    }
}

#[cfg(test)]
mod message_body_limit_tests {
    use super::*;
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;
    #[tokio::test]
    async fn oversized_messages_rejected_before_parsing_for_both_routers() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        for (route, uri) in [
            (router(), "/messages"),
            (router(), "/sessions/example/messages"),
            (messaging_router(), "/sessions/example/messages"),
        ] {
            let request = Request::builder()
                .method("POST")
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(" ".repeat(2 * 1024 * 1024 + 1)))
                .unwrap();
            let response = route
                .layer(Extension(app.clone()))
                .with_state(app.clone())
                .oneshot(request)
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        }
    }
}
