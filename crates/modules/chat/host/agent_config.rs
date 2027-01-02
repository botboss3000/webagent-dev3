//! Per-agent chat configuration overlays: agent-plane storage, effective documents for
//! enforcement and UI serving, and the agent-manager API. Chat owns the merge rules.
use crate::store::storage_limits::StorageUsageStoreExt;
use crate::{
    admin_agent_view, bad, conflict, json, now, Api, ApiError, App, Deserialize, Digest, HeaderMap,
    HeaderValue, IntoResponse, Json, Path, Query, Response, Result, Sha256, State, StatusCode,
    Store, Value,
};
use axum::Extension;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_accounts_host::AccountsStore;
use webagent_chat::agent_config::{self as overlays, Change, SaveError};
use webagent_chat::configuration::{
    parse_chat_preferences, read_chat_document, ChatModePreferences,
};

// The overlay record and effective chat document reads live with the chat storage crate.
use webagent_chat::controls::{self, Action, Viewer};
pub(crate) use webagent_chat_host_storage::chat_config::{chat, effective_chat, record};

/// Refuses `action` unless this chat's reader holds a control that allows it.
pub(crate) async fn require(app: &App, action: Action) -> std::result::Result<(), ApiError> {
    if crate::shared_chat::held(app).await?.allows(action) {
        Ok(())
    } else {
        Err(refused(action))
    }
}

/// What the acting person holds in a chat of `agent`, read fresh: for work that reaches here
/// without the chat's own access record (a tool call, message admission).
pub(crate) async fn held_by(app: &App, sid: &str, agent: &str) -> Result<controls::Held> {
    let access =
        crate::shared_chat::live_access(&app.store, crate::shared_chat::actor(app), sid, agent)
            .await?;
    Ok(chat(&app.store, agent).await?.held(&Viewer::of(&access)))
}

/// The models `access` may use in its own chats with the agent.
pub(crate) async fn level_models(
    store: &Store,
    agent: &str,
    access: &webagent_access::authority::LiveAccess,
) -> Result<webagent_models::levels::Allowed> {
    // Each link of the chain starts with its level: the person's own, then every level above.
    let ladder: Vec<&str> = access
        .capability_level
        .chain
        .iter()
        .filter_map(|(rungs, _)| rungs.first().map(String::as_str))
        .collect();
    let ladder = if ladder.is_empty() {
        vec![access.capability_level.id.as_str()]
    } else {
        ladder
    };
    if ladder[0] == "operator" {
        return Ok(Default::default());
    }
    let stored = record(store, agent, webagent_models::levels::DOCUMENT).await?;
    Ok(webagent_models::levels::allowed(&stored["overlay"], ladder))
}

/// `catalog` as those models leave it for a chat; the agent's own jobs keep the whole one.
pub(crate) fn narrowed(
    catalog: &crate::model_selection::Catalog,
    agent: &str,
    allowed: &webagent_models::levels::Allowed,
) -> crate::model_selection::Catalog {
    if allowed.unlimited() {
        return catalog.clone();
    }
    allowed.narrow(catalog, agent, |id| {
        let found = catalog.entries.get(id).and_then(|entry| {
            let connection = catalog.connections.get(&entry.connection_id)?;
            webagent_models::providers::efforts(
                connection.transport.provider_id(),
                &entry.upstream_model,
            )
            .ok()
        });
        found.map_or_else(Default::default, |found| (found.levels, found.default))
    })
}

pub(crate) fn refused(action: Action) -> ApiError {
    ApiError(StatusCode::FORBIDDEN, action.refusal())
}

/// Execution-mode preferences (default mode, Auto confirmation) for sessions of this agent.
pub(crate) async fn preferences(app: &App, agent: &str) -> Result<ChatModePreferences> {
    parse_chat_preferences(&effective_chat(&app.store, &app.chat_preferences_path, agent).await?)
}

/// The id of the execution mode a new chat of `agent` starts in, in this order: the agent's own
/// chat setting (its chat overlay's `default_mode`), a default explicitly saved on the agent
/// (`default_execution_mode_saved` in its modes `config`), the app-wide chat preference, then
/// the agent's stored default as before. An agent that never chose keeps the earlier behaviour.
pub(crate) async fn new_chat_mode(
    store: &Store,
    preferences: &std::path::Path,
    agent: &str,
    config: &Value,
) -> Result<String> {
    let (own, app_wide) = mode_sources(store, preferences, agent).await?;
    let stored = config["default_execution_mode"].as_str();
    let saved = stored.filter(|_| config["default_execution_mode_saved"] == true);
    Ok(own
        .as_deref()
        .or(saved)
        .or(app_wide.as_deref())
        .or(stored)
        .unwrap_or_default()
        .to_owned())
}

/// The two chat-preference defaults a new chat's mode may come from: the agent's own chat
/// setting (its `chat` overlay) and the app-wide one (the installation file).
pub(crate) async fn mode_sources(
    store: &Store,
    preferences: &std::path::Path,
    agent: &str,
) -> Result<(Option<String>, Option<String>)> {
    let own = parse_chat_preferences(&record(store, agent, "chat").await?["overlay"])?.default_mode;
    let app_wide = parse_chat_preferences(&read_chat_document(preferences).await?)?.default_mode;
    Ok((own, app_wide))
}

async fn base(app: &App, document: &str) -> Result<Value> {
    match document {
        "chat" => read_chat_document(&app.chat_preferences_path).await,
        overlays::WEB_DOCUMENT => Ok(webagent_webapp::web_config::load_live()?.base),
        overlays::WELCOME_DOCUMENT | webagent_models::levels::DOCUMENT => Ok(json!({})),
        controls::DOCUMENT => controls::live_value(),
        webagent_models::backup_policy::DOCUMENT => Ok(serde_json::to_value(
            webagent_models::backup_policy::BackupPolicy::live(),
        )?),
        _ => Err(anyhow::anyhow!("Unknown chat configuration document")),
    }
}

/// Whether `document` is one only an administrator manages: who may use which models, and the
/// backup models. The Chat designer's look, chat, welcome and controls are open to every manager.
fn administrator_document(document: &str) -> bool {
    matches!(
        document,
        webagent_models::levels::DOCUMENT | webagent_models::backup_policy::DOCUMENT
    )
}

/// The person `app` acts for may manage chat configuration at all: an active account that is not a
/// guest or a test account (a test persona's sign-in), and for [`administrator_document`] an
/// administrator. Read from the account row, so a request and the agent-tool bridge answer alike.
async fn may_configure(app: &App, document: &str) -> bool {
    let signed_as_test = app.identity.as_ref().is_some_and(|identity| {
        identity.kind == webagent_access::identity::CredentialKind::TestPersona
    });
    let principal = app
        .store
        .account_by_id(app.store.current_user_id())
        .await
        .ok()
        .flatten()
        .and_then(|account| webagent_access::Principal::from_account(&account).ok());
    let Some(principal) = principal.filter(|principal| principal.active()) else {
        return false;
    };
    if signed_as_test || principal.test_account || principal.role == webagent_access::Role::Guest {
        return false;
    }
    !administrator_document(document) || principal.administrator()
}

/// Same authority as the agent model page; denial and unknown documents look like absence. Members
/// manage their own agents' documents here (the Chat designer page), administrators also the model
/// documents ([`may_configure`]).
pub(crate) async fn managed(
    app: &App,
    agent: &str,
    document: &str,
) -> std::result::Result<Store, ApiError> {
    let allowed = overlays::known_document(document)
        && may_configure(app, document).await
        && app
            .store
            .agent_authority(app.store.current_user_id(), agent)
            .await
            .is_ok_and(|r| r["can_manage"] == true);
    if !allowed {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            "Agent chat configuration not found".into(),
        ));
    }
    Ok(admin_agent_view(app, agent).await?.store)
}

/// The agent's welcome for a caller admitted to it (session-creation authority), else `null`
/// (absence and denial look the same).
pub(crate) async fn welcome(app: &App, agent: &str) -> std::result::Result<Value, ApiError> {
    let admitted = agent.len() <= 128
        && app
            .store
            .live_access(app.store.current_user_id(), agent)
            .await
            .is_ok_and(|access| access.admitted());
    if !admitted {
        return Ok(Value::Null);
    }
    let stored = record(&app.store, agent, overlays::WELCOME_DOCUMENT).await?;
    Ok(overlays::welcome_view(&stored["overlay"]).unwrap_or(Value::Null))
}

/// Leave this agent's committed web revision in the folder the API process reads, so its open
/// chat streams can tell the look moved without a database read (the two roles share it, not
/// memory).
fn publish_look(agent: &str, revision: i64) {
    let folder = webagent_configuration::paths::runtime();
    let path = folder.join(webagent_chat::agent_config::look_file(agent));
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let temporary = path.with_extension("new");
    if std::fs::write(&temporary, revision.to_string()).is_ok() {
        let _ = std::fs::rename(&temporary, &path);
    }
}

/// `look_version` for this agent, or absent when the app's chat files can't be read.
fn look_version(revision: i64) -> Option<String> {
    let digest = controls::look_digest().ok()?;
    Some(webagent_chat::agent_config::look_version(&digest, revision))
}

/// A response with the look token a saved tab adopts, so it does not refetch what it wrote.
fn with_look(mut view: Value, revision: Option<i64>) -> Value {
    if let (Some(view), Some(revision)) = (view.as_object_mut(), revision) {
        if let Some(version) = look_version(revision) {
            view.insert("look_version".into(), json!(version));
        }
    }
    view
}

fn response(agent: &str, document: &str, record: &Value, base: &Value) -> Value {
    let mut view = json!({"agent_id":agent,"document":document,"overlay":record["overlay"],"revision":record["revision"],
        "effective":overlays::effective(document, base, &record["overlay"])});
    // The web editor shows each key's inherited value beside the agent's and any contrast warnings.
    if document == overlays::WEB_DOCUMENT {
        view["inherited"] = overlays::effective(document, base, &json!({}));
        view["warnings"] = json!(overlays::warnings(document, base, &record["overlay"]));
    }
    if document == controls::DOCUMENT {
        view["effective"] = controls::live().map_or(Value::Null, |(catalogue, _)| {
            catalogue.view(agent, &record["overlay"])
        });
    }
    view
}

/// This agent's look token, and the live-update pacing from the app's chat settings.
/// `{"version": "<token>", "live_update": {"enabled": bool, "jitter_ms": u64}}`.
pub(crate) async fn look(store: &Store, agent: &str) -> Result<Value> {
    let revision = chat(store, agent).await?.revision;
    let version = look_version(revision).unwrap_or_default();
    Ok(json!({"version": version, "revision": revision, "live_update": live_update()}))
}

/// `chat_common.live_update` from the app's chat settings; on by default, 5 s of jitter.
fn live_update() -> Value {
    let settings = webagent_configuration::live::read(
        webagent_chat::configuration::LIVE_PREFERENCES,
        64 * 1024,
        |_| Ok(()),
    )
    .ok()
    .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    .unwrap_or(Value::Null);
    let found = &settings["chat_common"]["live_update"];
    json!({
        "enabled": found["enabled"].as_bool().unwrap_or(true),
        "jitter_ms": found["jitter_ms"].as_u64().unwrap_or(5000).min(30000),
    })
}

#[derive(Deserialize)]
pub(crate) struct ResolvedArgs {
    agent: Option<String>,
    profile: Option<String>,
}

fn etag_matches(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get("if-none-match")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|tags| {
            tags.split(',')
                .map(|tag| tag.trim().trim_start_matches("W/"))
                .any(|tag| tag == etag || tag == "*")
        })
}

/// The chat of `agent` as a reader of the public settings route may see it, and who that reader
/// is there. A signed-in person admitted to the agent has their own level. Anyone else is a
/// visitor of an agent that takes signed-out visitors in the app (the main agent, or a share
/// link), and otherwise a visitor of the app's own chat: private, unknown and inactive agents
/// answer the same.
async fn reader(
    app: &App,
    caller: Option<&App>,
    agent: &str,
) -> std::result::Result<(controls::Chat, Viewer), ApiError> {
    if agent.len() <= 128 {
        if let Some(caller) = caller {
            let access = caller
                .store
                .live_access(caller.store.current_user_id(), agent)
                .await;
            if let Some(access) = access.ok().filter(|access| access.admitted()) {
                return Ok((chat(&caller.store, agent).await?, Viewer::of(&access)));
            }
        } else if webagent_app_access::guest_rules::guest_target(app, agent, true)
            .await?
            .is_some()
        {
            return Ok((chat(&app.store, agent).await?, Viewer::visitor()));
        }
    }
    let nobody = json!({"overlay":{},"revision":0});
    Ok((
        controls::Chat::load("", &nobody, &nobody)?,
        Viewer::visitor(),
    ))
}

/// `GET /config/web/chat/{file}`: the raw app file as before, or with `profile` (and `agent`) the
/// flat document base -> profile -> agent resolved for that mount, holding only the controls the
/// reader's level has ([`reader`]). `caller` is the signed-in App the optional authentication
/// layer put on the request, if any.
pub(crate) async fn resolved(
    State(app): State<App>,
    extensions: axum::http::Extensions,
    Path(file): Path<String>,
    Query(args): Query<ResolvedArgs>,
    headers: HeaderMap,
) -> std::result::Result<Response, ApiError> {
    use webagent_webapp::web_config;
    let relative = format!("chat/{file}");
    if args.agent.is_none() && args.profile.is_none() {
        return Ok(match webagent_webapp::pages::web_config(&relative) {
            Some(bytes) => ([("content-type", "application/json")], bytes).into_response(),
            None => StatusCode::NOT_FOUND.into_response(),
        });
    }
    let profile = args
        .profile
        .as_deref()
        .ok_or_else(|| bad("profile is required with agent"))?;
    if !web_config::PROFILES.contains(&profile) {
        return Err(bad("profile must be desktop, mobile or widget"));
    }
    let (resolved, digest, revision, held) = match args.agent.as_deref() {
        Some(agent) => {
            let (chat, viewer) = reader(&app, extensions.get::<App>(), agent).await?;
            let held = chat.held(&viewer);
            let found = chat.file(&file, profile, &held)?;
            (found, chat.digest, chat.revision, held.list().join(","))
        }
        // The app's own values for the editors and the shared files, with nothing left out.
        None => {
            let base = web_config::load_live()?.base;
            let found = web_config::resolve_file(&base, &file, profile, &json!({}))
                .map_err(|error| anyhow::anyhow!("{error}"))?;
            (found, controls::look_digest()?, 0, String::new())
        }
    };
    let Some(resolved) = resolved else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let mut hasher = Sha256::new();
    for part in [digest.as_str(), &file, profile, &held] {
        hasher.update(part.as_bytes());
        hasher.update([0]);
    }
    hasher.update(revision.to_le_bytes());
    let etag = format!("\"{}\"", hex::encode(&hasher.finalize()[..16]));
    let tag = HeaderValue::from_str(&etag).map_err(|error| anyhow::anyhow!("{error}"))?;
    let cache = ("cache-control", "private, no-cache");
    if etag_matches(&headers, &etag) {
        return Ok((
            StatusCode::NOT_MODIFIED,
            [("etag", tag)],
            [cache],
            [("vary", "cookie")],
        )
            .into_response());
    }
    if !resolved.dropped.is_empty() {
        tracing::warn!(
            "Web chat overlay names unknown controls: {}",
            resolved.dropped.join(", ")
        );
    }
    let body = serde_json::to_vec(&resolved.document).map_err(anyhow::Error::from)?;
    Ok((
        [("etag", tag)],
        [
            cache,
            ("vary", "cookie"),
            ("content-type", "application/json"),
        ],
        body,
    )
        .into_response())
}

pub(crate) async fn get(
    Extension(app): Extension<App>,
    Path((agent, document)): Path<(String, String)>,
) -> Api {
    // Anyone admitted to the agent reads its welcome (only {agent_id, welcome}); managers get the
    // full editor view below.
    if document == overlays::WELCOME_DOCUMENT {
        let manages = app
            .store
            .agent_authority(app.store.current_user_id(), &agent)
            .await
            .is_ok_and(|r| r["can_manage"] == true);
        if !manages {
            return Ok(Json(
                json!({"agent_id":agent,"welcome":welcome(&app, &agent).await?}),
            ));
        }
    }
    let store = managed(&app, &agent, &document).await?;
    let record = overlays::read(&store.agent_pool, &store, &agent, &document).await?;
    let mut view = response(&agent, &document, &record, &base(&app, &document).await?);
    if document == overlays::WELCOME_DOCUMENT {
        view["welcome"] = overlays::welcome_view(&record["overlay"]).unwrap_or(Value::Null);
    }
    let view = match &document[..] {
        overlays::WEB_DOCUMENT | controls::DOCUMENT => {
            with_look(view, Some(chat(&app.store, &agent).await?.revision))
        }
        _ => view,
    };
    Ok(Json(view))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PatchBody {
    patch: Value,
    expected_revision: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ResetBody {
    expected_revision: i64,
}

pub(crate) async fn patch(
    Extension(app): Extension<App>,
    Path((agent, document)): Path<(String, String)>,
    Json(body): Json<PatchBody>,
) -> Api {
    save(
        &app,
        &agent,
        &document,
        Change::Patch(&body.patch),
        body.expected_revision,
    )
    .await
}

pub(crate) async fn reset(
    Extension(app): Extension<App>,
    Path((agent, document)): Path<(String, String)>,
    Json(body): Json<ResetBody>,
) -> Api {
    save(
        &app,
        &agent,
        &document,
        Change::Reset,
        body.expected_revision,
    )
    .await
}

async fn save(app: &App, agent: &str, document: &str, change: Change<'_>, expected: i64) -> Api {
    let store = managed(app, agent, document).await?;
    // The owner pays for the models, so only the owner changes who may use them, as on the
    // Models page.
    if document == webagent_models::levels::DOCUMENT
        && app
            .store
            .agent_authority(app.store.current_user_id(), agent)
            .await?["owner_id"]
            != app.store.current_user_id()
    {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Only the agent's owner can change its models".into(),
        ));
    }
    app.store
        .check_agent_folder(agent)
        .await?
        .map_err(|message| ApiError(StatusCode::PAYLOAD_TOO_LARGE, message))?;
    // Agent storage limits may only lower the app ceiling for the same account tier.
    if let Change::Patch(patch) = &change {
        let limits = &patch["chat_limits"]["storage"]["user_storage_mb"];
        if !limits.is_null() {
            webagent_files::storage_policy::StoragePolicy::live()
                .map_err(|error| ApiError(StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?
                .check_agent_limits(limits)
                .map_err(|message| bad(&message))?;
        }
    }
    let base = base(app, document).await?;
    let record = overlays::save(
        &store.agent_pool,
        &store,
        agent,
        document,
        change,
        expected,
        &base,
        app.store.current_user_id(),
        now() as i64,
    )
    .await
    .map_err(|error| match error {
        SaveError::Conflict => conflict("Agent chat configuration changed; reload before saving"),
        SaveError::Invalid(message) => bad(&message),
        SaveError::Storage(error) => error.into(),
    })?;
    // The writer is the one place a web overlay commit happens (API, composer, tool), so the
    // look signal belongs here, after the commit and only when the revision moved.
    if matches!(document, overlays::WEB_DOCUMENT | controls::DOCUMENT)
        && record["revision"].as_i64() != Some(expected)
    {
        publish_look(agent, chat(&app.store, agent).await?.revision);
    }
    let view = response(agent, document, &record, &base);
    let view = match &document[..] {
        overlays::WEB_DOCUMENT | controls::DOCUMENT => {
            with_look(view, Some(chat(&app.store, agent).await?.revision))
        }
        _ => view,
    };
    Ok(Json(view))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn agent_api_requires_management_and_overlays_reach_enforcement() {
        let (root, mut app) = crate::runtime_tests::fixture().await;
        app.chat_preferences_path = root.path().join("host-chat.json");
        std::fs::write(
            &app.chat_preferences_path,
            json!({"chat_common":{"execution_mode":{"confirm_auto_mode":true}},
            "chat_limits":{"attachments":{"max_file_size_mb":10}}})
            .to_string(),
        )
        .unwrap();
        let path = |document: &str| Path(("shared_default".to_owned(), document.to_owned()));
        let body = |patch: Value, revision: i64| {
            Json(PatchBody {
                patch,
                expected_revision: revision,
            })
        };
        let saved = patch(
            Extension(app.clone()),
            path("chat"),
            body(
                json!({"chat_common":{"execution_mode":{"confirm_auto_mode":false}},
            "chat_limits":{"attachments":{"max_file_size_mb":50,"max_per_message":2}}}),
                0,
            ),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(
            (
                saved["revision"].clone(),
                saved["effective"]["chat_limits"]["attachments"].clone()
            ),
            (json!(1), json!({"max_file_size_mb":10,"max_per_message":2}))
        );
        assert!(
            !preferences(&app, "shared_default")
                .await
                .unwrap()
                .confirm_auto_mode
        );
        let limits = webagent_chat::configuration::parse_attachment_limits(
            &effective_chat(&app.store, &app.chat_preferences_path, "shared_default")
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            (limits.max_file_size_mb, limits.max_per_message),
            (Some(10), Some(2))
        );
        let stale = patch(
            Extension(app.clone()),
            path("chat"),
            body(json!({"x":1}), 0),
        )
        .await
        .unwrap_err();
        assert_eq!(stale.0, StatusCode::CONFLICT);
        // The session dropdown document no longer exists, for reads and writes alike.
        assert_eq!(
            patch(
                Extension(app.clone()),
                path("session_dropdown"),
                body(json!({"common":{"x":1}}), 0)
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            get(Extension(app.clone()), path("session_dropdown"))
                .await
                .unwrap_err()
                .0,
            StatusCode::NOT_FOUND
        );
        let cleared = reset(
            Extension(app.clone()),
            path("chat"),
            Json(ResetBody {
                expected_revision: 1,
            }),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(
            (cleared["overlay"].clone(), cleared["revision"].clone()),
            (json!({}), json!(2))
        );
        assert!(
            preferences(&app, "shared_default")
                .await
                .unwrap()
                .confirm_auto_mode
        );
        assert_eq!(
            get(Extension(app.clone()), path("unknown"))
                .await
                .unwrap_err()
                .0,
            StatusCode::NOT_FOUND
        );
        // A caller without agent administration sees absence, not the overlay.
        let guest = app.store.create_guest_account().await.unwrap();
        let mut outsider = app.clone();
        outsider.store = app
            .store
            .for_user(guest["user_id"].as_str().unwrap())
            .await
            .unwrap();
        assert_eq!(
            get(Extension(outsider.clone()), path("chat"))
                .await
                .unwrap_err()
                .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            patch(Extension(outsider), path("chat"), body(json!({"x":1}), 2))
                .await
                .unwrap_err()
                .0,
            StatusCode::NOT_FOUND
        );
    }
    /// A signed-in browser's cookie, as the diagnostics route tests make one.
    async fn browser_cookie(app: &App) -> String {
        let token = crate::runtime_tests::new_cookie();
        app.store
            .put_account_doc(
                &format!("auth:{}", crate::digest(&json!(token))),
                &json!({"csrf":"fixture","expires":crate::now()+3600,"generation":"fixture-generation"}),
            )
            .await
            .unwrap();
        format!("v3_session={token}")
    }

    async fn fetch(
        app: &App,
        uri: &str,
        cookie: Option<&str>,
        tag: Option<&str>,
    ) -> (StatusCode, Option<String>, Value) {
        use tower::ServiceExt;
        let mut request = axum::http::Request::builder().uri(uri);
        for (name, value) in [("cookie", cookie), ("if-none-match", tag)] {
            if let Some(value) = value {
                request = request.header(name, value);
            }
        }
        let response = crate::api::router(app.clone())
            .oneshot(request.body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap();
        let (status, etag) = (
            response.status(),
            response
                .headers()
                .get("etag")
                .map(|v| v.to_str().unwrap().to_owned()),
        );
        if status != StatusCode::NOT_MODIFIED {
            // A 200 that carries an ETag is revalidated and never stored for another caller.
            let cache = response
                .headers()
                .get("cache-control")
                .map(|value| value.to_str().unwrap().to_owned());
            let expected = if etag.is_some() {
                "private, no-cache"
            } else {
                "no-store"
            };
            assert_eq!(cache.as_deref(), Some(expected));
        }
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        (
            status,
            etag,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    #[tokio::test]
    async fn resolved_route_serves_base_then_the_admitted_callers_overlay_with_etag_and_304() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let cookie = browser_cookie(&app).await;
        let messages = "/config/web/chat/chat-messages.json";
        // Without agent or profile the raw file is served exactly as before (no ETag, no merge).
        let (status, etag, raw) = fetch(&app, messages, None, None).await;
        assert_eq!((status, etag), (StatusCode::OK, None));
        assert!(raw["common"]["user"].is_object() && raw.get("components").is_some());
        // Precedence: the plain public route still serves every other file, and a deeper path is not ours.
        assert_eq!(
            fetch(&app, "/config/web/styles.json", None, None).await.0,
            StatusCode::OK
        );
        assert_eq!(
            fetch(&app, "/config/web/chat/nested/x.json", None, None)
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        // A profile alone resolves the app's own files, flat, for everyone.
        let (status, base_tag, desktop) =
            fetch(&app, &format!("{messages}?profile=desktop"), None, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            (
                desktop["user"]["max_width_pct"].clone(),
                desktop.get("common")
            ),
            (json!(80), None)
        );
        let (_, _, mobile) = fetch(&app, &format!("{messages}?profile=mobile"), None, None).await;
        assert_eq!(mobile["padding_top_px"], 72);
        for (uri, expected) in [
            (
                format!("{messages}?profile=tablet"),
                StatusCode::BAD_REQUEST,
            ),
            (
                format!("{messages}?agent=shared_default"),
                StatusCode::BAD_REQUEST,
            ),
            (
                "/config/web/chat/chat-nope.json?profile=mobile".to_owned(),
                StatusCode::NOT_FOUND,
            ),
        ] {
            assert_eq!(fetch(&app, &uri, None, None).await.0, expected, "{uri}");
        }
        // The administrator saves an overlay for an agent they manage.
        let path = || Path(("shared_default".to_owned(), "web".to_owned()));
        let body = |patch: Value, revision: i64| {
            Json(PatchBody {
                patch,
                expected_revision: revision,
            })
        };
        let saved = patch(
            Extension(app.clone()),
            path(),
            body(
                json!({"bubble.user":{"common":{"user":{"max_width_pct":60}}}}),
                0,
            ),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(saved["revision"], 1);
        assert_eq!(
            saved["effective"]["components"]["bubble.user"]["desktop"]["user"]["max_width_pct"],
            60
        );
        assert_eq!(
            saved["inherited"]["components"]["bubble.user"]["desktop"]["user"]["max_width_pct"],
            80
        );
        let uri = format!("{messages}?agent=shared_default&profile=desktop");
        let (status, tag, agent_view) = fetch(&app, &uri, Some(&cookie), None).await;
        assert_eq!(
            (status, agent_view["user"]["max_width_pct"].clone()),
            (StatusCode::OK, json!(60))
        );
        let tag = tag.expect("an ETag");
        assert_ne!(Some(tag.clone()), base_tag);
        // Repeat with the tag: 304, no body. A different tag: the document again.
        assert_eq!(
            fetch(&app, &uri, Some(&cookie), Some(&tag)).await.0,
            StatusCode::NOT_MODIFIED
        );
        assert_eq!(
            fetch(&app, &uri, Some(&cookie), Some("\"other\"")).await.0,
            StatusCode::OK
        );
        // Another profile of the same agent has its own tag.
        let (_, mobile_tag, _) = fetch(
            &app,
            &format!("{messages}?agent=shared_default&profile=mobile"),
            Some(&cookie),
            None,
        )
        .await;
        assert_ne!(mobile_tag, Some(tag.clone()));
        // The main agent takes signed-out visitors: they see its look, with a visitor's controls.
        let (status, anonymous_tag, anonymous) = fetch(&app, &uri, None, None).await;
        assert_eq!(
            (status, anonymous["user"]["max_width_pct"].clone()),
            (StatusCode::OK, json!(60))
        );
        assert_ne!(anonymous_tag, base_tag);
        // An unknown agent answers with the app's values, the same signed in or out.
        let nobody = format!("{messages}?agent=nobody&profile=desktop");
        let (_, unknown_out, _) = fetch(&app, &nobody, None, None).await;
        let (status, unknown_tag, unknown) = fetch(
            &app,
            &format!("{messages}?agent=nobody&profile=desktop"),
            Some(&cookie),
            None,
        )
        .await;
        assert_eq!(
            (
                status,
                unknown["user"]["max_width_pct"].clone(),
                unknown_tag
            ),
            (StatusCode::OK, json!(80), unknown_out)
        );
        let (status, _, _) = fetch(&app, &uri, Some("v3_session=expired"), None).await;
        assert_eq!(status, StatusCode::OK);
        // Saving again moves the tag even when the document text is the same shape.
        let _ = patch(
            Extension(app.clone()),
            path(),
            body(
                json!({"bubble.user":{"mobile":{"user":{"max_width_pct":70}}}}),
                1,
            ),
        )
        .await
        .unwrap();
        let (_, newer, _) = fetch(&app, &uri, Some(&cookie), Some(&tag)).await;
        assert_ne!(newer, Some(tag));
        // A colour that could load or inject anything is refused with a reason, and nothing is stored.
        let refused = patch(
            Extension(app.clone()),
            path(),
            body(json!({"composer":{"common":{"surface":{"fill":{"light":"url(https://x.test/a.png)","dark":"tint"}}}}}), 2),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.0, StatusCode::BAD_REQUEST);
        assert!(refused.1.contains("url()"), "{}", refused.1);
        // A stale revision is a conflict.
        let stale = patch(
            Extension(app.clone()),
            path(),
            body(json!({"bubble.user":null}), 1),
        )
        .await
        .unwrap_err();
        assert_eq!(stale.0, StatusCode::CONFLICT);
        // Reset returns the app's values.
        let cleared = reset(
            Extension(app.clone()),
            path(),
            Json(ResetBody {
                expected_revision: 2,
            }),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(cleared["overlay"], json!({}));
        let (_, _, after) = fetch(&app, &uri, Some(&cookie), None).await;
        assert_eq!(after["user"]["max_width_pct"], 80);
    }

    #[tokio::test]
    async fn web_document_management_is_not_found_for_callers_who_cannot_manage_the_agent() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let guest = app.store.create_guest_account().await.unwrap();
        let mut outsider = app.clone();
        outsider.store = app
            .store
            .for_user(guest["user_id"].as_str().unwrap())
            .await
            .unwrap();
        let path = || Path(("shared_default".to_owned(), "web".to_owned()));
        assert_eq!(
            get(Extension(outsider.clone()), path())
                .await
                .unwrap_err()
                .0,
            StatusCode::NOT_FOUND
        );
        let body = Json(PatchBody {
            patch: json!({}),
            expected_revision: 0,
        });
        assert_eq!(
            patch(Extension(outsider.clone()), path(), body)
                .await
                .unwrap_err()
                .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            reset(
                Extension(outsider),
                path(),
                Json(ResetBody {
                    expected_revision: 0
                })
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::NOT_FOUND
        );
    }
}
