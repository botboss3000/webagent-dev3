//! The agent Model page's shared draft and Publish. Managers edit one draft per agent (models,
//! roles, backups, mode models, efforts and compaction settings); runs keep using the live
//! roster and thresholds until Publish applies both. Credentials never pass through here.
use super::{authority, denied};
use crate::model_selection::{AgentModels, Catalog, Retired};
use crate::{Api, ApiError, App, State};
use axum::{extract::Path, http::StatusCode, Extension, Json};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use webagent_models::compaction::{self, AppDefaults, ModelDraft};
use webagent_models::model_draft::{self, StoredDraft};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DraftSave {
    /// The draft revision this edit is based on (0 when none was stored).
    revision: u64,
    draft: ModelDraft,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DraftRevision {
    revision: u64,
}

/// What is live for the agent, as the draft and its checks compare with it.
struct Live {
    /// The manager's catalog view, offered models included.
    view: Catalog,
    /// The published draft: the live roster (empty when the agent has none) and agent-wide
    /// settings.
    draft: ModelDraft,
    defaults: crate::context_compaction::Config,
}

impl Live {
    fn revision(&self) -> u64 {
        self.draft.roster.revision
    }
}

async fn load_live(app: &App, identity: &Value, agent: &str) -> Result<Live, ApiError> {
    let rights = authority(app, identity, agent, true).await?;
    let view =
        webagent_models::api::selection::manager_view(&app.models_runtime(), identity, agent)
            .await?;
    let roster = view
        .agent_models
        .get(agent)
        .cloned()
        .unwrap_or_else(|| AgentModels {
            retired_limits: Retired,
            efforts: BTreeMap::new(),
            agent_id: agent.to_owned(),
            owner_id: rights["owner_id"].as_str().unwrap_or_default().to_owned(),
            entry_ids: Vec::new(),
            roles: BTreeMap::new(),
            mode_models: BTreeMap::new(),
            aliases: BTreeMap::new(),
            compaction: BTreeMap::new(),
            revision: 0,
        });
    let defaults = crate::context_compaction::Config::read(&app.compaction_config_path)?;
    let store = app.store.for_agent(agent).await?;
    let compaction = crate::context_compaction::agent_thresholds(&store, agent)
        .await?
        .map(|thresholds| thresholds.agent_wide())
        .unwrap_or_default();
    Ok(Live {
        view,
        draft: ModelDraft { roster, compaction },
        defaults,
    })
}

/// The agent's fixed context in tokens: instructions, skills and tool schemas, as the
/// context-composition estimate measures them.
async fn fixed_tokens(app: &App, identity: &Value, agent: &str) -> Result<usize, ApiError> {
    let Json(composition) = crate::api::ability_admin::composition(
        State(app.clone()),
        Extension(identity.clone()),
        Path(agent.to_owned()),
    )
    .await?;
    Ok(composition["tokens"]
        .as_u64()
        .and_then(|tokens| usize::try_from(tokens).ok())
        .unwrap_or(0))
}

fn app_defaults(defaults: &crate::context_compaction::Config) -> AppDefaults {
    AppDefaults {
        tail_tokens: defaults.tail_tokens,
        summary_tokens: defaults.summary_tokens,
        output_tokens: defaults.output_tokens,
    }
}

/// The draft's publish problems, as both the warnings and the Publish refusal use them.
async fn problems(
    app: &App,
    identity: &Value,
    agent: &str,
    live: &Live,
    draft: &ModelDraft,
) -> Result<Vec<compaction::Problem>, ApiError> {
    let windows = model_draft::windows(&live.view, &draft.roster);
    let fixed = fixed_tokens(app, identity, agent).await?;
    Ok(compaction::publish_problems(
        draft,
        &windows,
        &app_defaults(&live.defaults),
        fixed,
    ))
}

/// The Model page's draft view: the stored draft, or the live setup when none is stored, with
/// each text model's effective limits and every publish problem.
async fn view(app: &App, identity: &Value, agent: &str, live: &Live) -> Api {
    let stored = app.store.models_repository().model_draft(agent).await?;
    let (draft, revision, base) = match &stored {
        Some(stored) => (
            stored.draft.clone(),
            stored.revision,
            stored.published_revision,
        ),
        None => (live.draft.clone(), 0, live.revision()),
    };
    let windows = model_draft::windows(&live.view, &draft.roster);
    let fixed = fixed_tokens(app, identity, agent).await?;
    let defaults = app_defaults(&live.defaults);
    let problems = compaction::publish_problems(&draft, &windows, &defaults, fixed);
    let mut models = serde_json::Map::new();
    for (id, window) in &windows {
        let limits = compaction::limits(
            draft.roster.compaction.get(id),
            window,
            defaults.output_tokens,
        );
        let provider_cache = live
            .view
            .entries
            .get(id)
            .and_then(|entry| {
                live.view
                    .connections
                    .get(&entry.connection_id)
                    .map(|c| (entry, c))
            })
            .map(|(entry, connection)| {
                webagent_models::providers::cache_timeout_minutes(
                    connection.transport.provider_id(),
                    &entry.upstream_model,
                )
            });
        models.insert(
            id.clone(),
            json!({"name":window.name,"context_tokens":window.context_tokens,
                "max_output_tokens":window.max_output_tokens,"limits":limits,
                "provider_cache_timeout_minutes":provider_cache}),
        );
    }
    let mut normalized = draft.clone();
    normalized.roster.revision = live.revision();
    let unpublished = stored.is_some() && normalized != live.draft;
    let stale = stored.is_some() && base != live.revision();
    let config = &live.defaults;
    Ok(Json(json!({
        "agent_id": agent,
        "revision": revision,
        "base_revision": base,
        "published_revision": live.revision(),
        "unpublished": unpublished,
        "stale": stale,
        "draft": draft,
        "models": models,
        "defaults": {"tail_tokens":config.tail_tokens,"summary_tokens":config.summary_tokens,
            "max_summary_bytes":config.max_summary_bytes,
            "summary_reserve_bytes":config.summary_reserve_bytes,
            "merge_tokens":config.merge_tokens,"min_fold_tokens":config.min_fold_tokens,
            "max_source_bytes":config.max_source_bytes,
            "tool_result_preview_bytes":config.tool_result_preview_bytes,
            "output_tokens":config.output_tokens},
        "fixed_tokens": fixed,
        "problems": problems,
        "can_publish": stored.is_some() && !stale && problems.is_empty(),
    })))
}

/// `GET /models/agents/{id}/model-draft`: the shared draft, or the live setup when none.
pub(super) async fn read(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(agent): Path<String>,
) -> Api {
    let live = load_live(&app, &identity, &agent).await?;
    view(&app, &identity, &agent, &live).await
}

/// `PUT /models/agents/{id}/model-draft`: save the whole draft over revision `revision`.
/// Problems are warnings here; only malformed drafts and stale revisions are refused.
pub(super) async fn save(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(agent): Path<String>,
    Json(input): Json<DraftSave>,
) -> Api {
    let live = load_live(&app, &identity, &agent).await?;
    let mut draft = input.draft;
    if draft.roster.agent_id != agent {
        return Err(denied());
    }
    // Identity and record revision are the server's.
    draft.roster.owner_id = live.draft.roster.owner_id.clone();
    draft.roster.revision = live.revision();
    draft.roster.prune_references();
    draft
        .compaction
        .validate()
        .map_err(|error| crate::bad(&error.to_string()))?;
    // The draft roster must be one the catalog would accept, over models this manager sees.
    let mut check = live.view.clone();
    let mut roster = draft.roster.clone();
    roster.revision = roster.revision.max(1);
    check.agent_models.insert(agent.clone(), roster);
    check.validate().map_err(|_| {
        crate::bad("Invalid draft: check its models, roles, backups, mode models and limits")
    })?;
    let saved = app
        .store
        .models_repository()
        .save_model_draft(&agent, &draft, input.revision, live.revision())
        .await?;
    if saved.is_none() {
        return Err(crate::conflict(
            "Another manager changed this draft; reload it before saving",
        ));
    }
    view(&app, &identity, &agent, &live).await
}

/// `POST /models/agents/{id}/model-draft/publish`: apply draft revision `revision` to the live
/// roster and compaction settings, or refuse it listing every problem. The draft is kept when
/// Publish is refused.
pub(super) async fn publish(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(agent): Path<String>,
    Json(input): Json<DraftRevision>,
) -> Api {
    let live = load_live(&app, &identity, &agent).await?;
    let stored: StoredDraft = app
        .store
        .models_repository()
        .model_draft(&agent)
        .await?
        .ok_or_else(|| crate::conflict("There is no draft to publish"))?;
    if stored.revision != input.revision {
        return Err(crate::conflict(
            "Another manager changed this draft; reload it before publishing",
        ));
    }
    if stored.published_revision != live.revision() {
        return Err(crate::conflict(
            "The published models changed since this draft started; discard it and start again",
        ));
    }
    let problems = problems(&app, &identity, &agent, &live, &stored.draft).await?;
    if !problems.is_empty() {
        let list: Vec<String> = problems
            .iter()
            .map(|p| format!("- {}", p.message))
            .collect();
        return Err(ApiError(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("Publish refused:\n{}", list.join("\n")),
        ));
    }
    let mut roster = stored.draft.roster.clone();
    roster.owner_id = live.draft.roster.owner_id.clone();
    roster.revision = live.revision().max(1);
    let mut input_catalog = live.view.clone();
    let untouched_empty =
        live.revision() == 0 && roster.entry_ids.is_empty() && roster.roles.is_empty();
    if !untouched_empty {
        input_catalog.agent_models.insert(agent.clone(), roster);
    }
    // Agent-wide settings first, so a refused roster write can put them back.
    let previous =
        crate::agents_api::publish_compaction_settings(&app, &agent, &stored.draft.compaction)
            .await?;
    let saved = webagent_models::api::selection::save_catalog(
        &app.models_runtime(),
        &identity,
        &agent,
        input_catalog,
    )
    .await;
    if let Err(error) = saved {
        crate::agents_api::restore_compaction_thresholds(&app, &agent, previous).await?;
        return Err(error.into());
    }
    app.store
        .models_repository()
        .delete_model_draft(&agent, stored.revision)
        .await?;
    let live = load_live(&app, &identity, &agent).await?;
    view(&app, &identity, &agent, &live).await
}

/// `POST /models/agents/{id}/model-draft/discard`: drop draft revision `revision`; the page
/// shows the live setup again.
pub(super) async fn discard(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(agent): Path<String>,
    Json(input): Json<DraftRevision>,
) -> Api {
    let live = load_live(&app, &identity, &agent).await?;
    if !app
        .store
        .models_repository()
        .delete_model_draft(&agent, input.revision)
        .await?
    {
        return Err(crate::conflict(
            "Another manager changed this draft; reload it before discarding",
        ));
    }
    view(&app, &identity, &agent, &live).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_selection::{ModelRole, RoleAssignment, Transport};
    use crate::runtime_tests::{fixture, selection_fixture};
    use webagent_accounts_host::AccountsStore;

    const AGENT: &str = "shared_default";

    /// The selection fixture with known windows: "one" is a 1M DeepSeek model, "two" a 256k
    /// subscription model, and "two" is "one"'s backup on shared_default.
    async fn windowed(app: &App) -> Catalog {
        let mut catalog = selection_fixture(app).await;
        catalog.connections.get_mut("one").unwrap().transport = Transport::Deepseek;
        catalog.entries.get_mut("one").unwrap().upstream_model = "deepseek-flash".into();
        catalog.entries.get_mut("two").unwrap().upstream_model = "gpt-6-sol".into();
        app.store
            .save_model_catalog(&catalog, catalog.revision)
            .await
            .unwrap()
    }

    fn admin() -> Value {
        json!({"_user_id":"admin"})
    }

    async fn get(app: &App) -> Value {
        read(State(app.clone()), Extension(admin()), Path(AGENT.into()))
            .await
            .unwrap()
            .0
    }

    async fn put(app: &App, revision: u64, draft: &Value) -> Result<Value, ApiError> {
        let input = serde_json::from_value(json!({"revision":revision,"draft":draft})).unwrap();
        save(
            State(app.clone()),
            Extension(admin()),
            Path(AGENT.into()),
            Json(input),
        )
        .await
        .map(|json| json.0)
    }

    async fn send(
        app: &App,
        revision: u64,
        action: fn(State<App>, Extension<Value>, Path<String>, Json<DraftRevision>) -> Pending,
    ) -> Result<Value, ApiError> {
        action(
            State(app.clone()),
            Extension(admin()),
            Path(AGENT.into()),
            Json(DraftRevision { revision }),
        )
        .await
        .map(|json| json.0)
    }

    type Pending = std::pin::Pin<Box<dyn std::future::Future<Output = Api> + Send>>;

    fn publish_action(
        state: State<App>,
        identity: Extension<Value>,
        agent: Path<String>,
        input: Json<DraftRevision>,
    ) -> Pending {
        Box::pin(publish(state, identity, agent, input))
    }

    fn discard_action(
        state: State<App>,
        identity: Extension<Value>,
        agent: Path<String>,
        input: Json<DraftRevision>,
    ) -> Pending {
        Box::pin(discard(state, identity, agent, input))
    }

    fn kinds(view: &Value) -> Vec<(String, String)> {
        view["problems"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    p["kind"].as_str().unwrap().to_owned(),
                    p["entry_id"].as_str().unwrap_or("").to_owned(),
                )
            })
            .collect()
    }

    /// One shared draft: edits stay out of the live roster until Publish, a stale revision is
    /// refused, Publish refuses a Compaction model too small for the 1M model and lists why,
    /// then applies roster and agent-wide settings together and clears the draft.
    #[tokio::test]
    async fn drafts_publish_only_when_compaction_can_hold_every_ceiling() {
        let (_root, app) = fixture().await;
        let catalog = windowed(&app).await;
        let live_roster = catalog.agent_models[AGENT].clone();
        let view = get(&app).await;
        assert_eq!(view["revision"], 0);
        assert_eq!(view["unpublished"], false);
        assert_eq!(view["can_publish"], false);
        assert_eq!(kinds(&view), [("compaction_missing".into(), String::new())]);
        assert_eq!(view["models"]["one"]["context_tokens"], 1_048_576);
        assert!(
            view["models"]["two"]["limits"]["trigger_tokens"]
                .as_u64()
                .unwrap()
                > 0
        );
        assert!(view["models"]["two"]["provider_cache_timeout_minutes"].is_u64());
        // Draft a 256k Compaction model: saved, but a warning, and not live.
        let mut draft = view["draft"].clone();
        draft["roster"]["roles"]["compaction"] = json!({"entry_id":"two"});
        let saved = put(&app, 0, &draft).await.unwrap();
        assert_eq!(saved["revision"], 1);
        assert_eq!(saved["unpublished"], true);
        assert_eq!(
            kinds(&saved),
            [("compaction_too_small".into(), "two".into())]
        );
        assert!(put(&app, 0, &draft).await.is_err(), "stale revision");
        let refused = send(&app, 1, publish_action).await.unwrap_err();
        assert_eq!(refused.0, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(refused.1.contains("Compaction model"), "{}", refused.1);
        assert_eq!(
            app.store.model_catalog().await.unwrap().agent_models[AGENT],
            live_roster
        );
        // The 1M model without its 256k backup can compact for every model.
        draft["roster"]["roles"]["compaction"] = json!({"entry_id":"one"});
        draft["roster"]["aliases"] = json!({});
        draft["roster"]["compaction"] =
            json!({"two":{"trigger_tokens":100_000,"summarizer":"compaction"}});
        draft["compaction"] = json!({"tail_tokens":30_000,"fold_when_cache_lost":false});
        let saved = put(&app, 1, &draft).await.unwrap();
        assert_eq!(saved["can_publish"], true, "{saved}");
        let published = send(&app, 2, publish_action).await.unwrap();
        assert_eq!(published["revision"], 0);
        assert_eq!(published["unpublished"], false);
        let roster = &app.store.model_catalog().await.unwrap().agent_models[AGENT];
        assert_eq!(
            roster.roles[&ModelRole::Compaction],
            RoleAssignment::new("one")
        );
        assert!(roster.aliases.is_empty());
        assert_eq!(roster.compaction["two"].trigger_tokens, Some(100_000));
        assert_eq!(roster.revision, live_roster.revision + 1);
        let store = app.store.for_agent(AGENT).await.unwrap();
        let thresholds = crate::context_compaction::agent_thresholds(&store, AGENT)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(thresholds.tail_tokens, 30_000);
        assert!(!thresholds.fold_when_cache_lost);
        assert!(send(&app, 2, publish_action).await.is_err(), "nothing left");
    }

    /// A draft started before the live roster changed cannot be published; discarding needs
    /// the current revision. Other accounts cannot read the draft.
    #[tokio::test]
    async fn stale_drafts_are_refused_and_only_managers_reach_them() {
        let (_root, app) = fixture().await;
        let mut catalog = windowed(&app).await;
        let draft = get(&app).await["draft"].clone();
        put(&app, 0, &draft).await.unwrap();
        let roster = catalog.agent_models.get_mut(AGENT).unwrap();
        roster.efforts.insert("one".into(), "high".into());
        app.store
            .save_model_catalog(&catalog, catalog.revision)
            .await
            .unwrap();
        let view = get(&app).await;
        assert_eq!(view["stale"], true);
        let refused = send(&app, 1, publish_action).await.unwrap_err();
        assert_eq!(refused.0, StatusCode::CONFLICT);
        assert!(send(&app, 7, discard_action).await.is_err());
        let discarded = send(&app, 1, discard_action).await.unwrap();
        assert_eq!(discarded["revision"], 0);
        assert_eq!(discarded["draft"]["roster"]["efforts"]["one"], "high");
        let outsider = app
            .store
            .create_user_account("draft-outsider", "long-hash-placeholder")
            .await
            .unwrap();
        let outsider = json!({"_user_id":outsider["user_id"]});
        assert!(
            read(State(app.clone()), Extension(outsider), Path(AGENT.into()))
                .await
                .is_err()
        );
    }

    /// Restricted credentials never reach the draft routes.
    #[test]
    fn draft_routes_refuse_widget_and_agent_browser_credentials() {
        use crate::api::credential_routes::{agent_browser_may_read, widget_may};
        for path in [
            "/api/v3/models/agents/{id}/model-draft",
            "/api/v3/models/agents/{id}/model-draft/publish",
            "/api/v3/models/agents/{id}/model-draft/discard",
        ] {
            for method in [
                axum::http::Method::GET,
                axum::http::Method::PUT,
                axum::http::Method::POST,
            ] {
                assert!(!widget_may(&method, Some(path)), "{path}");
            }
            assert!(!agent_browser_may_read(Some(path)), "{path}");
        }
    }

    /// The release-time copy appoints System as Compaction only where that model and its
    /// backups hold every ceiling, once.
    #[tokio::test]
    async fn system_becomes_compaction_only_where_it_fits() {
        let (_root, app) = fixture().await;
        let mut catalog = windowed(&app).await;
        // agent-a's System model "one" has no backup; shared_default's has the 256k "two".
        catalog
            .agent_models
            .get_mut("agent-a")
            .unwrap()
            .aliases
            .remove("one");
        app.store
            .save_model_catalog(&catalog, catalog.revision)
            .await
            .unwrap();
        sqlx::query("DELETE FROM docs WHERE key='model_selection:compaction_from_system:v1'")
            .execute(&app.store.models_pool)
            .await
            .unwrap();
        let repository = app.store.models_repository();
        repository.appoint_compaction_from_system().await.unwrap();
        let copied = app.store.model_catalog().await.unwrap();
        assert_eq!(
            copied.agent_models["agent-a"]
                .roles
                .get(&ModelRole::Compaction),
            Some(&RoleAssignment::new("one"))
        );
        assert!(!copied.agent_models[AGENT]
            .roles
            .contains_key(&ModelRole::Compaction));
        // Recorded: a second run changes nothing, even after the roster would now fit.
        let mut cleared = copied.clone();
        cleared.agent_models.get_mut(AGENT).unwrap().aliases.clear();
        let cleared = app
            .store
            .save_model_catalog(&cleared, cleared.revision)
            .await
            .unwrap();
        repository.appoint_compaction_from_system().await.unwrap();
        assert_eq!(app.store.model_catalog().await.unwrap(), cleared);
    }
}
