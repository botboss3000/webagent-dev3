//! Per-agent chat configuration overlays: agent-plane storage, effective documents for
//! enforcement and UI serving, and the agent-manager API. Chat owns the merge rules.
use crate::{
    admin_agent_view, bad, conflict, json, now, Api, ApiError, App, Deserialize, Digest, HeaderMap,
    HeaderValue, IntoResponse, Json, Path, PathBuf, Query, Response, Result, Sha256, State,
    StatusCode, Store, Value,
};
#[cfg(test)]
use webagent_accounts_host::AccountsStore;
use webagent_chat::agent_config::{self as overlays, Change, SaveError};
use webagent_chat::configuration::{
    parse_chat_preferences, read_chat_document, ChatModePreferences,
};

/// Read one agent's stored overlay record through that agent's database.
async fn record(store: &Store, agent: &str, document: &str) -> Result<Value> {
    let view = store.for_agent(agent).await?;
    overlays::read(&view.agent_pool, &view, agent, document).await
}

/// Effective chat.json for an agent: the installation base with that agent's valid overlay.
pub(crate) async fn effective_chat(
    store: &Store,
    base: &std::path::Path,
    agent: &str,
) -> Result<Value> {
    let base = read_chat_document(base).await?;
    Ok(overlays::effective(
        "chat",
        &base,
        &record(store, agent, "chat").await?["overlay"],
    ))
}

/// Execution-mode preferences (default mode, Auto confirmation) for sessions of this agent.
pub(crate) async fn preferences(app: &App, agent: &str) -> Result<ChatModePreferences> {
    parse_chat_preferences(&effective_chat(&app.store, &app.chat_ui_config_path, agent).await?)
}

/// Replace the UI response's `chat_ui` with the agent's effective document and add its dropdown overlay.
pub(crate) async fn apply_to_ui_config(
    store: &Store,
    agent: &str,
    value: &mut Value,
) -> Result<()> {
    let chat = record(store, agent, "chat").await?;
    let dropdown = record(store, agent, "session_dropdown").await?;
    value["chat_ui"] = overlays::effective("chat", &value["chat_ui"], &chat["overlay"]);
    // The browser merges this overlay over the published component JSON.
    value["components"] = json!({"session_dropdown":
        overlays::effective("session_dropdown", &json!({}), &dropdown["overlay"])});
    Ok(())
}

/// The published session-dropdown component JSON, from the same UI root the app serves.
fn session_dropdown_base(_state: &std::path::Path) -> Value {
    webagent_webapp::pages::ui_config("chat/controls/session-dropdown/session-dropdown.json")
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

async fn base(app: &App, document: &str) -> Result<Value> {
    match document {
        "chat" => read_chat_document(&app.chat_ui_config_path).await,
        overlays::WEB_DOCUMENT => Ok(webagent_webapp::web_config::load_live()?.base),
        webagent_models::backup_policy::DOCUMENT => Ok(serde_json::to_value(
            webagent_models::backup_policy::BackupPolicy::live(),
        )?),
        _ => Ok(session_dropdown_base(&app.store.root)),
    }
}

/// Same authority as the agent model page; denial and unknown documents look like absence.
async fn managed(app: &App, agent: &str, document: &str) -> std::result::Result<Store, ApiError> {
    let allowed = overlays::known_document(document)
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

fn response(agent: &str, document: &str, record: &Value, base: &Value) -> Value {
    let mut view = json!({"agent_id":agent,"document":document,"overlay":record["overlay"],"revision":record["revision"],
        "effective":overlays::effective(document, base, &record["overlay"])});
    // The web editor shows each key's inherited value beside the agent's and any contrast warnings.
    if document == overlays::WEB_DOCUMENT {
        view["inherited"] = overlays::effective(document, base, &json!({}));
        view["warnings"] = json!(overlays::warnings(document, base, &record["overlay"]));
    }
    view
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

/// `GET /config/web/chat/{file}`: the raw app file as before, or with `profile` (and `agent`) the
/// flat document base -> profile -> agent resolved for that mount. The agent's overlay applies
/// only for a signed-in caller admitted to that agent (session-creation authority); anyone else
/// gets the app's own values, never an error. `caller` is the signed-in App the optional
/// authentication layer put on the request, if any.
pub(crate) async fn resolved(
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
    let loaded = web_config::load_live()?;
    let (mut overlay, mut revision) = (json!({}), 0);
    if let (Some(agent), Some(caller)) = (args.agent.as_deref(), extensions.get::<App>()) {
        let admitted = agent.len() <= 128
            && caller
                .store
                .live_access(caller.store.current_user_id(), agent)
                .await
                .is_ok_and(|access| access.admitted());
        if admitted {
            let stored = record(&caller.store, agent, overlays::WEB_DOCUMENT).await?;
            revision = stored["revision"].as_i64().unwrap_or(0);
            // An overlay the current app files no longer accept is ignored, as in `effective`.
            if web_config::check(&loaded.base, &stored["overlay"]).is_ok() {
                overlay = stored["overlay"].clone();
            }
        }
    }
    let Some(resolved) = web_config::resolve_file(&loaded.base, &file, profile, &overlay)
        .map_err(|error| anyhow::anyhow!("{error}"))?
    else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let mut hasher = Sha256::new();
    for part in [loaded.digest.as_str(), &file, profile] {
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
    State(app): State<App>,
    Path((agent, document)): Path<(String, String)>,
) -> Api {
    let store = managed(&app, &agent, &document).await?;
    let record = overlays::read(&store.agent_pool, &store, &agent, &document).await?;
    Ok(Json(response(
        &agent,
        &document,
        &record,
        &base(&app, &document).await?,
    )))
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
    State(app): State<App>,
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
    State(app): State<App>,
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
    Ok(Json(response(agent, document, &record, &base)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn agent_api_requires_management_and_overlays_reach_enforcement_and_ui() {
        let (root, mut app) = crate::runtime_tests::fixture().await;
        app.chat_ui_config_path = root.path().join("host-chat.json");
        std::fs::write(
            &app.chat_ui_config_path,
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
            State(app.clone()),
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
            &effective_chat(&app.store, &app.chat_ui_config_path, "shared_default")
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            (limits.max_file_size_mb, limits.max_per_message),
            (Some(10), Some(2))
        );
        let stale = patch(State(app.clone()), path("chat"), body(json!({"x":1}), 0))
            .await
            .unwrap_err();
        assert_eq!(stale.0, StatusCode::CONFLICT);
        let invalid = patch(
            State(app.clone()),
            path("session_dropdown"),
            body(json!({"other":{"x":1}}), 0),
        )
        .await
        .unwrap_err();
        assert_eq!(invalid.0, StatusCode::BAD_REQUEST);
        let _ = patch(
            State(app.clone()),
            path("session_dropdown"),
            body(json!({"mobile":{"footer":{"enabled":false}}}), 0),
        )
        .await
        .unwrap();
        let mut ui = json!({"chat_ui":{"chat_common":{}}});
        apply_to_ui_config(&app.store, "shared_default", &mut ui)
            .await
            .unwrap();
        assert_eq!(
            ui["chat_ui"]["chat_common"]["execution_mode"]["confirm_auto_mode"],
            false
        );
        assert_eq!(
            ui["components"]["session_dropdown"],
            json!({"mobile":{"footer":{"enabled":false}}})
        );
        let cleared = reset(
            State(app.clone()),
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
            get(State(app.clone()), path("unknown"))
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
            get(State(outsider.clone()), path("chat"))
                .await
                .unwrap_err()
                .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            patch(State(outsider), path("chat"), body(json!({"x":1}), 2))
                .await
                .unwrap_err()
                .0,
            StatusCode::NOT_FOUND
        );
    }
    /// A signed-in browser's cookie, as the diagnostics route tests make one.
    async fn browser_cookie(app: &App) -> String {
        let token = uuid::Uuid::new_v4().to_string();
        app.store
            .put(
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
        assert_eq!(mobile["padding_top_px"], 56);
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
            State(app.clone()),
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
        // A caller who is not signed in gets the app's values and the app's tag, never an error.
        let (status, anonymous_tag, anonymous) = fetch(&app, &uri, None, None).await;
        assert_eq!(
            (status, anonymous["user"]["max_width_pct"].clone()),
            (StatusCode::OK, json!(80))
        );
        assert_eq!(anonymous_tag, base_tag);
        // An unknown agent id, and a stale cookie, are the same: base only.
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
            (StatusCode::OK, json!(80), base_tag.clone())
        );
        let (status, _, _) = fetch(&app, &uri, Some("v3_session=expired"), None).await;
        assert_eq!(status, StatusCode::OK);
        // Saving again moves the tag even when the document text is the same shape.
        patch(
            State(app.clone()),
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
            State(app.clone()),
            path(),
            body(json!({"composer":{"common":{"surface":{"fill":{"light":"url(https://x.test/a.png)","dark":"tint"}}}}}), 2),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.0, StatusCode::BAD_REQUEST);
        assert!(refused.1.contains("url()"), "{}", refused.1);
        // A stale revision is a conflict.
        let stale = patch(
            State(app.clone()),
            path(),
            body(json!({"bubble.user":null}), 1),
        )
        .await
        .unwrap_err();
        assert_eq!(stale.0, StatusCode::CONFLICT);
        // Reset returns the app's values.
        let cleared = reset(
            State(app.clone()),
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
            get(State(outsider.clone()), path()).await.unwrap_err().0,
            StatusCode::NOT_FOUND
        );
        let body = Json(PatchBody {
            patch: json!({}),
            expected_revision: 0,
        });
        assert_eq!(
            patch(State(outsider.clone()), path(), body)
                .await
                .unwrap_err()
                .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            reset(
                State(outsider),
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
