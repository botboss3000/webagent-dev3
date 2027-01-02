//! The agent Model page's shared draft and Publish. Managers edit one draft per agent (models,
//! roles, backups, mode models, efforts and compaction settings); runs keep using the live
//! roster and thresholds until Publish applies both. A replacement API key is sealed in the
//! owner's credential store at once; the draft holds only its reference, and Publish makes it
//! live. Keys never enter the draft, its view or events.
use super::{authority, denied};
use crate::model_selection::ModelSelectionStoreExt;
use crate::model_selection::{AgentModels, Catalog, ModelRole, Retired};
use crate::platform_catalog::PlatformModelsStoreExt;
use crate::store::StoreRootExt;
use crate::{Api, ApiError, App, State};
use axum::{extract::Path, http::StatusCode, Extension, Json};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use webagent_app_models::ModelsAppExt;
use webagent_models::compaction::{self, AppDefaults, EntryDetails, ModelDraft};
use webagent_models::model_draft::{self, StoredDraft};
use webagent_models::platform_catalog::Snapshot;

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

/// `PUT /agents/{id}/model-draft/keys/{connection_id}`: a replacement API key for Publish.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DraftKey {
    revision: u64,
    api_key: String,
    #[serde(default)]
    custom: Option<webagent_models::custom::Custom>,
}

/// What is live for the agent, as the draft and its checks compare with it.
struct Live {
    /// The manager's catalog view, offered models included.
    view: Catalog,
    /// The published draft: the live roster (empty when the agent has none) and agent-wide
    /// settings.
    draft: ModelDraft,
    defaults: crate::context_compaction::Config,
    /// The published Model Catalog, for the limits and effort of adopted catalog models.
    published: Option<Snapshot>,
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
    let published = app
        .store
        .models_repository()
        .platform_roster()
        .await?
        .and_then(|roster| roster.published().cloned());
    let store = app.store.for_agent(agent).await?;
    let compaction = crate::context_compaction::agent_thresholds((&store), agent)
        .await?
        .map(|thresholds| thresholds.agent_wide())
        .unwrap_or_default();
    Ok(Live {
        view,
        draft: ModelDraft {
            roster,
            compaction,
            entries: BTreeMap::new(),
            pending_keys: BTreeMap::new(),
        },
        defaults,
        published,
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
        tail_percent: defaults.tail_percent,
        tail_floor_tokens: defaults.tail_floor_tokens,
        summary_tokens: defaults.summary_tokens,
        output_tokens: defaults.output_tokens,
        summary_reserve_tokens: defaults.summary_reserve_bytes
            / compaction::SETTING_BYTES_PER_TOKEN,
        merge_percent: defaults.merge_percent,
        merge_floor_tokens: defaults.merge_floor_tokens,
        min_fold_tokens: defaults.min_fold_tokens,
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
    let catalog = model_draft::with_details(&live.view, draft);
    let windows = model_draft::windows(&catalog, &draft.roster, live.published.as_ref());
    let fixed = fixed_tokens(app, identity, agent).await?;
    let defaults = app_defaults(&live.defaults);
    let mut found = compaction::publish_problems(draft, &windows, &defaults, fixed);
    compaction::allow_published_fold_room(
        &mut found,
        draft,
        &live.draft,
        &windows,
        &defaults,
        fixed,
    );
    found.extend(model_draft::grant_problems(&catalog, agent, &draft.roster));
    Ok(found)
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
    let catalog = model_draft::with_details(&live.view, &draft);
    let windows = model_draft::windows(&catalog, &draft.roster, live.published.as_ref());
    let fixed = fixed_tokens(app, identity, agent).await?;
    let defaults = app_defaults(&live.defaults);
    let mut problems = compaction::publish_problems(&draft, &windows, &defaults, fixed);
    compaction::allow_published_fold_room(
        &mut problems,
        &draft,
        &live.draft,
        &windows,
        &defaults,
        fixed,
    );
    problems.extend(model_draft::grant_problems(&catalog, agent, &draft.roster));
    let mut models = serde_json::Map::new();
    for (id, window) in &windows {
        let limits = compaction::limits(
            draft.roster.compaction.get(id),
            window,
            defaults.output_tokens,
            &draft.compaction,
        );
        let provider_cache = catalog
            .entries
            .get(id)
            .and_then(|entry| {
                catalog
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
        // An adopted catalog model's limits and effort, as the Model Catalog sets them.
        let catalog_effort = model_draft::catalog_source(&catalog, id, live.published.as_ref())
            .and_then(|source| source.effort.clone());
        models.insert(
            id.clone(),
            json!({"name":window.name,"context_tokens":window.context_tokens,
                "full_context_tokens":window.full_context_tokens,"context_source":window.context_source,
                "max_output_tokens":window.max_output_tokens,"max_input_tokens":window.max_input_tokens,"limits":limits,
                "provider_cache_timeout_minutes":provider_cache,"catalog":window.catalog,
                "catalog_effort":catalog_effort,
                "bytes_per_token":window.assumed_bytes_per_token()}),
        );
    }
    let mut normalized = draft.clone();
    normalized.roster.revision = live.revision();
    let unpublished = stored.is_some() && normalized != live.draft;
    let stale = stored.is_some() && base != live.revision();
    let config = &live.defaults;
    // References stay server side: the page sees which connections wait for a new key.
    let pending_keys: Vec<Value> = draft
        .pending_keys
        .keys()
        .map(|connection| {
            let entry_ids: Vec<&String> = catalog
                .entries
                .values()
                .filter(|entry| &entry.connection_id == connection)
                .map(|entry| &entry.id)
                .collect();
            json!({"connection_id":connection,"entry_ids":entry_ids})
        })
        .collect();
    let mut shown = draft.clone();
    shown.pending_keys.clear();
    Ok(Json(json!({
        "agent_id": agent,
        "revision": revision,
        "base_revision": base,
        "published_revision": live.revision(),
        "unpublished": unpublished,
        "stale": stale,
        "draft": shown,
        "pending_keys": pending_keys,
        // The live setup, so the page can list and undo each change from it.
        "published": live.draft,
        "models": models,
        // The sizes the policy keeps in bytes show as tokens, like the draft's. A blank
        // ceiling is each model's own limit; the card draws its bar to the largest of them.
        "defaults": {"trigger_percent":compaction::DEFAULT_TRIGGER_PERCENT,
            "ceiling_tokens":windows.iter().filter_map(|(id, window)| {
                compaction::limits(draft.roster.compaction.get(id), window, None, &Default::default())
            }).map(|limits| limits.ceiling_tokens).max(),
            "output_tokens":config.output_tokens.unwrap_or(compaction::DEFAULT_OUTPUT_TOKENS),
            "tail_percent":config.tail_percent,"tail_floor_tokens":config.tail_floor_tokens,
            "summary_tokens":config.summary_tokens,
            "max_summary_tokens":config.max_summary_bytes / compaction::SETTING_BYTES_PER_TOKEN,
            "summary_reserve_tokens":config.summary_reserve_bytes / compaction::SETTING_BYTES_PER_TOKEN,
            "merge_percent":config.merge_percent,"merge_floor_tokens":config.merge_floor_tokens,
            "min_fold_tokens":config.min_fold_tokens},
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
    // A row's own output is an agent-wide setting: drop any a client sends.
    for row in draft.roster.compaction.values_mut() {
        *row = std::mem::take(row).agent_row();
    }
    draft.roster.compaction.retain(|_, row| !row.is_blank());
    draft
        .compaction
        .validate()
        .map_err(|error| crate::bad(&error.to_string()))?;
    draft.entries = owned_details(&live, std::mem::take(&mut draft.entries))?;
    // Pending keys are the server's: a client's references are never stored.
    let stored = app.store.models_repository().model_draft(&agent).await?;
    // The first model added to an agent that never had a Default becomes Default.
    let had_default = [Some(&live.draft), stored.as_ref().map(|s| &s.draft)]
        .into_iter()
        .flatten()
        .any(|d| d.roster.roles.contains_key(&ModelRole::Standard));
    if !had_default {
        let catalog = model_draft::with_details(&live.view, &draft);
        model_draft::default_first_model(&mut draft.roster, &catalog);
    }
    draft.pending_keys = stored
        .map(|stored| stored.draft.pending_keys)
        .unwrap_or_default();
    // The draft roster must be one the catalog would accept, over models this manager sees.
    let mut check = model_draft::with_details(&live.view, &draft);
    let mut roster = draft.roster.clone();
    roster.revision = roster.revision.max(1);
    if roster
        .entry_ids
        .iter()
        .any(|id| !check.entries.contains_key(id))
    {
        return Err(crate::bad(
            "The draft names a model this agent does not have. Add a shared catalog model first \
             (POST /api/v3/models/agents/{id}/adoptions), then save the draft again",
        ));
    }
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

/// The draft's entry edits that change something, refused unless each names an entry of the
/// agent's owner in the manager's view (never a catalog or adopted model).
fn owned_details(
    live: &Live,
    entries: BTreeMap<String, EntryDetails>,
) -> Result<BTreeMap<String, EntryDetails>, ApiError> {
    let owner = &live.draft.roster.owner_id;
    let mut kept = BTreeMap::new();
    for (id, details) in entries {
        let entry = live
            .view
            .entries
            .get(&id)
            .filter(|entry| {
                &entry.owner_id == owner
                    && !id.starts_with("platform:")
                    && !live.view.platform_sources.contains_key(&id)
            })
            .ok_or_else(|| crate::bad("Only the owner's own models can be edited here"))?;
        let current = EntryDetails {
            display_name: entry.display_name.clone(),
            capabilities: entry.capabilities.clone(),
            bridge_clients: entry.bridge_clients.clone(),
            bridge_route: entry.bridge_route.clone(),
            auto_resume_on_usage_reset: entry.auto_resume_on_usage_reset,
        };
        if details != current {
            kept.insert(id, details);
        }
    }
    Ok(kept)
}

/// The caller, when they own `agent` (only the owner changes its models' keys).
async fn agent_owner(app: &App, identity: &Value, agent: &str) -> Result<String, ApiError> {
    let rights = authority(app, identity, agent, true).await?;
    let caller =
        webagent_models::api::selection::principal(&app.models_runtime(), identity).await?;
    if rights["owner_id"].as_str() != Some(caller.user_id.as_str()) {
        return Err(denied());
    }
    Ok(caller.user_id)
}

/// `PUT /models/agents/{id}/model-draft/keys/{connection_id}`: seal a replacement API key for
/// one of the owner's connections now and hold its reference in the draft until Publish. A
/// key already waiting for that connection is deleted.
pub(super) async fn key_set(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path((agent, connection)): Path<(String, String)>,
    Json(input): Json<DraftKey>,
) -> Api {
    let live = load_live(&app, &identity, &agent).await?;
    let owner = agent_owner(&app, &identity, &agent).await?;
    if !live.view.connections.contains_key(&connection) {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            "Connection not found".into(),
        ));
    }
    let runtime = app.models_runtime();
    let reference = webagent_models::api::selection::stage_connection_key(
        &runtime,
        &identity,
        &connection,
        input.api_key,
        input.custom,
    )
    .await?;
    let repository = app.store.models_repository();
    let mut draft = match repository.model_draft(&agent).await? {
        Some(stored) if stored.revision == input.revision => Some(stored.draft),
        None if input.revision == 0 => Some(live.draft.clone()),
        _ => None,
    };
    let saved = match draft.as_mut() {
        Some(draft) => {
            let previous = draft
                .pending_keys
                .insert(connection.clone(), reference.clone());
            let saved = repository
                .save_model_draft(&agent, draft, input.revision, live.revision())
                .await?;
            if saved.is_some() {
                if let Some(previous) = previous {
                    webagent_models::api::selection::forget_staged_key(&runtime, &owner, &previous)
                        .await?;
                }
            }
            saved
        }
        None => None,
    };
    if saved.is_none() {
        webagent_models::api::selection::forget_staged_key(&runtime, &owner, &reference).await?;
        return Err(crate::conflict(
            "Another manager changed this draft; reload it before saving",
        ));
    }
    view(&app, &identity, &agent, &live).await
}

/// `DELETE /models/agents/{id}/model-draft/keys/{connection_id}`: drop the key waiting for
/// Publish on that connection and delete its sealed copy.
pub(super) async fn key_delete(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path((agent, connection)): Path<(String, String)>,
    Json(input): Json<DraftRevision>,
) -> Api {
    let live = load_live(&app, &identity, &agent).await?;
    let owner = agent_owner(&app, &identity, &agent).await?;
    let repository = app.store.models_repository();
    let stored = repository
        .model_draft(&agent)
        .await?
        .filter(|stored| stored.revision == input.revision)
        .ok_or_else(|| {
            crate::conflict("Another manager changed this draft; reload it before saving")
        })?;
    let mut draft = stored.draft;
    let Some(reference) = draft.pending_keys.remove(&connection) else {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            "No key waits for this connection".into(),
        ));
    };
    if repository
        .save_model_draft(&agent, &draft, input.revision, live.revision())
        .await?
        .is_none()
    {
        return Err(crate::conflict(
            "Another manager changed this draft; reload it before saving",
        ));
    }
    webagent_models::api::selection::forget_staged_key(&app.models_runtime(), &owner, &reference)
        .await?;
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
    // The owner's entry edits (owned rows only, as save checked) go out with the roster.
    let mut details = stored.draft.clone();
    details.entries = owned_details(&live, details.entries)?;
    let mut input_catalog = model_draft::with_details(&live.view, &details);
    let untouched_empty =
        live.revision() == 0 && roster.entry_ids.is_empty() && roster.roles.is_empty();
    if !untouched_empty {
        input_catalog.agent_models.insert(agent.clone(), roster);
    }
    // Agent-wide settings first, so a refused roster write can put them back.
    let previous =
        crate::agents_api::publish_compaction_settings(&app, &agent, &stored.draft.compaction)
            .await?;
    let clients = super::names_clients(input_catalog.entries.values());
    let owned = crate::harness_bridge::owned_client_ids(&app, &identity, clients).await?;
    let saved = webagent_models::api::selection::save_catalog(
        &app.models_runtime(),
        &identity,
        &agent,
        input_catalog,
        &owned,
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
    // Waiting keys go live last: each connection now names its new key, the old one deleted.
    let owner = &live.draft.roster.owner_id;
    for (connection, reference) in &stored.draft.pending_keys {
        webagent_models::api::selection::swap_connection_key(
            &app.models_runtime(),
            owner,
            connection,
            reference,
        )
        .await?;
    }
    let live = load_live(&app, &identity, &agent).await?;
    view(&app, &identity, &agent, &live).await
}

/// The agent's models and the one its chats start with, for somebody who manages it.
pub(crate) async fn default_model(
    app: &App,
    identity: &Value,
    agent: &str,
) -> Result<Value, ApiError> {
    Ok(shown_default(&load_live(app, identity, agent).await?))
}

fn shown_default(live: &Live) -> Value {
    let roster = &live.draft.roster;
    let models: Vec<Value> = roster
        .entry_ids
        .iter()
        .filter_map(|id| live.view.entries.get(id))
        .map(|entry| {
            json!({"model": entry.id, "name": entry.display_name,
                "efforts": entry_efforts(&live.view, &entry.id),
                "default_effort": roster.efforts.get(&entry.id)})
        })
        .collect();
    let current = roster.roles.get(&ModelRole::Standard);
    let current = current.map(|assigned| assigned.entry_id.as_str());
    json!({"agent": roster.agent_id,
        "current": {"model": current,
            "effort": current.and_then(|id| roster.efforts.get(id))},
        "modes_with_their_own_model": roster.mode_models,
        "models": models})
}

/// The efforts the model of entry `id` takes.
fn entry_efforts(catalog: &Catalog, id: &str) -> Vec<String> {
    let entry = catalog.entries.get(id);
    entry
        .and_then(|entry| Some((entry, catalog.connections.get(&entry.connection_id)?)))
        .and_then(|(entry, connection)| {
            let provider = connection.transport.provider_id();
            webagent_models::providers::efforts(provider, &entry.upstream_model).ok()
        })
        .map(|efforts| efforts.levels)
        .unwrap_or_default()
}

/// Make `model`, one of the agent's own list, the one its chats start with, through the same
/// draft and Publish as the Model page. Changes waiting there are never published along.
pub(crate) async fn set_default_model(
    app: &App,
    identity: &Value,
    agent: &str,
    model: &str,
    effort: Option<String>,
) -> Result<Value, ApiError> {
    let live = load_live(app, identity, agent).await?;
    let mut draft = live.draft.clone();
    if !draft.roster.entry_ids.iter().any(|id| id == model) {
        return Err(crate::bad(
            "This agent has no such model; use a model that list_models gives for it",
        ));
    }
    if let Some(effort) = effort {
        if !entry_efforts(&live.view, model).contains(&effort) {
            return Err(crate::bad("The model does not take this effort"));
        }
        draft.roster.efforts.insert(model.to_owned(), effort);
    }
    let stored = app.store.models_repository().model_draft(agent).await?;
    if stored.is_some() {
        return Err(crate::conflict(
            "The agent's Model page has changes that are not published. Publish or discard them \
             there first",
        ));
    }
    let assigned = crate::model_selection::RoleAssignment::new(model);
    draft.roster.roles.insert(ModelRole::Standard, assigned);
    let state = || State(app.clone());
    let person = || Extension(identity.clone());
    let path = || Path(agent.to_owned());
    let input = DraftSave { revision: 0, draft };
    let Json(saved) = save(state(), person(), path(), Json(input)).await?;
    let revision = saved["revision"].as_u64().unwrap_or(0);
    let published = publish(state(), person(), path(), Json(DraftRevision { revision })).await;
    if let Err(refused) = published {
        // Nothing went live, so the page must not show a change nobody made there.
        if let Err(error) =
            discard(state(), person(), path(), Json(DraftRevision { revision })).await
        {
            tracing::warn!(error = %error.1, "A refused model change is still in the draft");
        }
        return Err(refused);
    }
    default_model(app, identity, agent).await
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
    let repository = app.store.models_repository();
    let pending = repository
        .model_draft(&agent)
        .await?
        .filter(|stored| stored.revision == input.revision)
        .map(|stored| stored.draft.pending_keys)
        .unwrap_or_default();
    if !repository
        .delete_model_draft(&agent, input.revision)
        .await?
    {
        return Err(crate::conflict(
            "Another manager changed this draft; reload it before discarding",
        ));
    }
    // Keys waiting for Publish go with the draft.
    let owner = &live.draft.roster.owner_id;
    for reference in pending.values() {
        webagent_models::api::selection::forget_staged_key(&app.models_runtime(), owner, reference)
            .await?;
    }
    view(&app, &identity, &agent, &live).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_selection::ModelSelectionStoreExt;
    use crate::model_selection::{ModelRole, RoleAssignment, Transport};
    use crate::runtime_tests::{fixture, selection_fixture};
    use webagent_accounts_host::AccountsStore;

    const AGENT: &str = "shared_default";

    /// The selection fixture with known windows: "one" is a 1M DeepSeek model, "two" a 256k
    /// subscription model, and "two" is "one"'s backup on shared_default.
    async fn windowed(app: &App) -> Catalog {
        let mut catalog = selection_fixture(app).await;
        catalog.connections.get_mut("one").unwrap().transport = Transport::DEEPSEEK;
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

    /// #435 audit: a model already on the published roster whose connection was revoked,
    /// newly appointed to a role. The draft view names the revoked connection and refuses
    /// Publish, and Publish answers 422 with the same named check (not the general text).
    #[tokio::test]
    async fn a_role_given_a_model_with_a_revoked_connection_is_named_before_publish() {
        let (_root, app) = fixture().await;
        let mut catalog = windowed(&app).await;
        assert!(
            catalog.agent_models[AGENT]
                .entry_ids
                .contains(&"one".to_owned()),
            "\"one\" is on the published roster"
        );
        let connection = catalog.entries["one"].connection_id.clone();
        catalog.connections.get_mut(&connection).unwrap().revoked = true;
        app.store
            .save_model_catalog(&catalog, catalog.revision)
            .await
            .unwrap();
        let view = get(&app).await;
        let mut draft = view["draft"].clone();
        draft["roster"]["roles"]["system_default"] = json!({"entry_id":"one"});
        draft["roster"]["roles"]["compaction"] = json!({"entry_id":"one"});
        let saved = put(&app, 0, &draft).await.unwrap();
        assert_eq!(saved["can_publish"], false, "{saved}");
        let named: Vec<&Value> = saved["problems"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["kind"] == "not_granted")
            .collect();
        assert_eq!(named.len(), 1, "{saved}");
        assert_eq!(named[0]["entry_id"], "one");
        assert!(
            named[0]["message"].as_str().unwrap().contains("revoked"),
            "{saved}"
        );
        let ApiError(status, message) = send(&app, 1, publish_action).await.unwrap_err();
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(message.contains("connection is revoked"), "{message}");
    }

    /// One shared draft: edits stay out of the live roster until Publish, a stale revision is
    /// refused, Publish refuses a Compaction model too small for the 1M model and lists why,
    /// then applies roster and agent-wide settings together and clears the draft.
    #[tokio::test]
    async fn drafts_publish_once_a_compaction_model_is_appointed() {
        let (_root, app) = fixture().await;
        let catalog = windowed(&app).await;
        let live_roster = catalog.agent_models[AGENT].clone();
        let view = get(&app).await;
        assert_eq!(view["revision"], 0);
        assert_eq!(view["unpublished"], false);
        assert_eq!(view["can_publish"], false);
        // An agent saved before the System default existed is asked for one; its empty
        // Compaction slot uses the Modes default meanwhile, so compaction is not missing.
        assert_eq!(
            kinds(&view),
            [("system_default_missing".to_owned(), String::new())]
        );
        assert_eq!(
            view["models"]["one"]["context_tokens"],
            json!(webagent_models::providers::context(
                webagent_models::provider::ProviderId::DEEPSEEK,
                "deepseek-flash"
            ))
        );
        assert!(
            view["models"]["two"]["limits"]["trigger_tokens"]
                .as_u64()
                .unwrap()
                > 0
        );
        assert!(view["models"]["two"]["provider_cache_timeout_minutes"].is_u64());
        // A 256k Compaction model is saved with no warning: its window need not hold every
        // ceiling on the agent.
        let mut draft = view["draft"].clone();
        draft["roster"]["roles"]["compaction"] = json!({"entry_id":"two"});
        draft["roster"]["roles"]["system_default"] = json!({"entry_id":"one"});
        let saved = put(&app, 0, &draft).await.unwrap();
        assert_eq!(saved["revision"], 1);
        assert_eq!(saved["unpublished"], true);
        assert_eq!(saved["can_publish"], true, "{saved}");
        assert!(put(&app, 0, &draft).await.is_err(), "stale revision");
        assert_eq!(
            app.store
                .model_catalog_of("admin")
                .await
                .unwrap()
                .agent_models[AGENT],
            live_roster
        );
        // Publish the 1M model as the Compaction model instead.
        draft["roster"]["roles"]["compaction"] = json!({"entry_id":"one"});
        draft["roster"]["aliases"] = json!({});
        draft["roster"]["compaction"] =
            json!({"two":{"trigger_tokens":120_000,"summarizer":"compaction"}});
        draft["compaction"] = json!({"tail_floor_tokens":30_000,"ceiling_tokens":400_000,
            "fold_when_cache_lost":false});
        let saved = put(&app, 1, &draft).await.unwrap();
        assert_eq!(saved["can_publish"], true, "{saved}");
        let published = send(&app, 2, publish_action).await.unwrap();
        assert_eq!(published["revision"], 0);
        assert_eq!(published["unpublished"], false);
        let roster = &app
            .store
            .model_catalog_of("admin")
            .await
            .unwrap()
            .agent_models[AGENT];
        assert_eq!(
            roster.roles[&ModelRole::Compaction],
            RoleAssignment::new("one")
        );
        assert!(roster.aliases.is_empty());
        assert_eq!(roster.compaction["two"].trigger_tokens, Some(120_000));
        assert_eq!(roster.revision, live_roster.revision + 1);
        let store = app.store.for_agent(AGENT).await.unwrap();
        let thresholds = crate::context_compaction::agent_thresholds((&store), AGENT)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(thresholds.tail_floor_tokens, Some(30_000));
        assert_eq!(thresholds.ceiling_tokens, Some(400_000));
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

    /// #801: a model the agent does not have is refused naming the step that adds it.
    #[tokio::test]
    async fn a_draft_naming_a_model_the_agent_lacks_says_to_add_it() {
        let (_root, app) = fixture().await;
        windowed(&app).await;
        let mut draft = get(&app).await["draft"].clone();
        let ids = draft["roster"]["entry_ids"].as_array_mut().unwrap();
        ids.push(json!("platform:model_not_added"));
        let refused = put(&app, 0, &draft).await.unwrap_err();
        assert_eq!(refused.0, StatusCode::BAD_REQUEST);
        assert!(refused.1.contains("/adoptions"), "{}", refused.1);
    }

    async fn key(app: &App, revision: u64, api_key: &str) -> Result<Value, ApiError> {
        let input = serde_json::from_value(json!({"revision":revision,"api_key":api_key})).unwrap();
        key_set(
            State(app.clone()),
            Extension(admin()),
            Path((AGENT.into(), "one".into())),
            Json(input),
        )
        .await
        .map(|json| json.0)
    }

    async fn pending_ref(app: &App) -> Option<String> {
        app.store
            .models_repository()
            .model_draft(AGENT)
            .await
            .unwrap()
            .and_then(|stored| stored.draft.pending_keys.get("one").cloned())
    }

    async fn secret(app: &App, reference: &str) -> Option<Value> {
        app.store
            .model_credential("admin", reference)
            .await
            .unwrap()
    }

    /// A replacement key is sealed at once but stays out of the live connection, the draft
    /// view and client control until Publish swaps it in and deletes the old key; entry
    /// details go live at the same Publish.
    #[tokio::test]
    async fn pending_keys_and_entry_details_apply_only_at_publish() {
        let (_root, app) = fixture().await;
        windowed(&app).await;
        let view = key(&app, 0, "fixture-first-pending").await.unwrap();
        assert_eq!(view["revision"], 1);
        assert_eq!(view["unpublished"], true);
        assert_eq!(
            view["pending_keys"],
            json!([{"connection_id":"one","entry_ids":["one"]}])
        );
        assert!(view["draft"].get("pending_keys").is_none());
        let first = pending_ref(&app).await.unwrap();
        assert!(!view.to_string().contains(&first));
        assert!(!view.to_string().contains("fixture-first-pending"));
        assert_eq!(
            secret(&app, &first).await.unwrap()["api_key"],
            "fixture-first-pending"
        );
        let live = |app: &App| {
            let app = app.clone();
            async move { app.store.model_catalog_of("admin").await.unwrap() }
        };
        assert_eq!(
            live(&app).await.connections["one"].credential_ref,
            "credential:one"
        );
        // A stale revision is refused and its sealed copy dropped; a newer key replaces the
        // waiting one and deletes it.
        assert_eq!(
            key(&app, 0, "fixture-stale-key").await.unwrap_err().0,
            StatusCode::CONFLICT
        );
        key(&app, 1, "fixture-second-pending").await.unwrap();
        let second = pending_ref(&app).await.unwrap();
        assert!(secret(&app, &first).await.is_none());
        // A client cannot set or clear pending keys through a draft save.
        let mut draft = get(&app).await["draft"].clone();
        draft["pending_keys"] = json!({"two":"credential:one"});
        draft["roster"]["roles"]["compaction"] = json!({"entry_id":"one"});
        draft["roster"]["roles"]["system_default"] = json!({"entry_id":"one"});
        draft["roster"]["aliases"] = json!({});
        draft["roster"]["compaction"] =
            json!({"two":{"trigger_tokens":120_000,"summarizer":"compaction"}});
        let capabilities = live(&app).await.entries["two"].capabilities.clone();
        draft["entries"] =
            json!({"two":{"display_name":"Renamed two","capabilities":capabilities}});
        let saved = put(&app, 2, &draft).await.unwrap();
        let stored = app
            .store
            .models_repository()
            .model_draft(AGENT)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            stored.draft.pending_keys,
            BTreeMap::from([("one".into(), second.clone())])
        );
        assert_eq!(saved["models"]["two"]["name"], "Renamed two");
        assert_eq!(live(&app).await.entries["two"].display_name, "model-two");
        // Details of a model the owner does not have are refused.
        let mut foreign = draft.clone();
        foreign["entries"] = json!({"missing":{"display_name":"X","capabilities":["text"]}});
        assert!(put(&app, 3, &foreign).await.is_err());
        assert_eq!(saved["can_publish"], true, "{saved}");
        send(&app, 3, publish_action).await.unwrap();
        let catalog = live(&app).await;
        assert_eq!(catalog.connections["one"].credential_ref, second);
        assert_eq!(catalog.entries["two"].display_name, "Renamed two");
        assert!(secret(&app, "credential:one").await.is_none());
        assert_eq!(
            secret(&app, &second).await.unwrap()["api_key"],
            "fixture-second-pending"
        );
        // Discarding a draft deletes the key waiting in it.
        key(&app, 0, "fixture-discarded-key").await.unwrap();
        let waiting = pending_ref(&app).await.unwrap();
        send(&app, 1, discard_action).await.unwrap();
        assert!(secret(&app, &waiting).await.is_none());
        assert_eq!(live(&app).await.connections["one"].credential_ref, second);
    }

    /// Restricted credentials never reach the draft routes.
    #[test]
    fn draft_routes_refuse_widget_and_agent_browser_credentials() {
        use crate::api::credential_routes::{agent_browser_may_read, widget_may};
        for path in [
            "/api/v3/models/agents/{id}/model-draft",
            "/api/v3/models/agents/{id}/model-draft/publish",
            "/api/v3/models/agents/{id}/model-draft/discard",
            "/api/v3/models/agents/{id}/model-draft/keys/{connection_id}",
        ] {
            for method in [
                axum::http::Method::GET,
                axum::http::Method::PUT,
                axum::http::Method::POST,
                axum::http::Method::DELETE,
            ] {
                assert!(!widget_may(&method, Some(path)), "{path}");
            }
            assert!(!agent_browser_may_read(Some(path)), "{path}");
        }
    }
}
