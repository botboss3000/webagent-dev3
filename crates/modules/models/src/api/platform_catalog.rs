//! Models endpoint policy and mutations. Root supplies authenticated identity and route extraction.
use super::{Api, ApiError};
use crate::compaction::{self, ModelWindow};
use crate::platform_catalog::{Entry, Mutation, Roster};
use crate::providers;
use crate::{runtime::Runtime, storage::RuntimeStorage};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub expected_revision: u64,
    pub entries: BTreeMap<String, Entry>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fence {
    pub expected_revision: u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rollback {
    pub expected_revision: u64,
    pub revision: u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyUpdate {
    pub expected_revision: u64,
    pub api_key: Option<String>,
}
pub async fn mutate<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: &Value,
    expected: u64,
    operation: Mutation,
) -> Api {
    let _guard = app.gate.lock().await;
    super::administrator(app, identity).await?;
    let current = app.store.platform_roster().await?;
    if current.as_ref().map_or(0, |r| r.revision) != expected {
        return Err(super::conflict(
            "Catalog revision changed; reload before saving",
        ));
    }
    // Validate on a private copy before persistence; immutable history is never client writable.
    match &operation {
        Mutation::Draft { entries } => {
            let mut probe = current.clone().unwrap_or(crate::platform_catalog::Roster {
                revision: 1,
                draft: BTreeMap::new(),
                published_revision: None,
                history: vec![],
            });
            probe.draft = entries.clone();
            probe
                .validate()
                .map_err(|_| super::bad("Invalid catalog metadata"))?;
            // Limits and effort must fit each model they change for.
            let output = app_output_tokens();
            for entry in entries.values() {
                let old = current
                    .as_ref()
                    .and_then(|roster| roster.draft.get(&entry.id));
                let unchanged = old.is_some_and(|old| {
                    (
                        &old.compaction,
                        &old.effort,
                        &old.upstream_model,
                        &old.transport,
                    ) == (
                        &entry.compaction,
                        &entry.effort,
                        &entry.upstream_model,
                        &entry.transport,
                    )
                });
                if let Some(problem) = (!unchanged).then(|| entry.limits_problem(output)).flatten()
                {
                    return Err(super::bad(&problem));
                }
            }
        }
        Mutation::Publish { rollback } => {
            let mut probe = current
                .clone()
                .ok_or_else(|| super::bad("Save a draft first"))?;
            probe
                .publish(expected, *rollback)
                .map_err(|_| super::bad("Publication unavailable"))?;
        }
    }
    let roster = app
        .store
        .mutate_platform_roster(
            expected,
            operation,
            identity["_user_id"].as_str().unwrap_or(""),
        )
        .await?;
    let models = draft_limits(Some(&roster));
    Ok(Json(json!({"roster":roster,"models":models})))
}
/// Reads the app catalog; before its first save it is an empty, unpublished draft.
pub async fn read<C: RuntimeStorage>(app: &Runtime<'_, C>, identity: Value) -> Api {
    super::administrator(&app, &identity).await?;
    let roster = app.store.platform_roster().await?;
    let pending_keys = app.store.platform_pending_keys().await?;
    let models = draft_limits(roster.as_ref());
    let ids: Vec<String> = roster
        .as_ref()
        .map(|roster| roster.draft.keys().cloned().collect())
        .unwrap_or_default();
    let health = app.store.admin_health_view(&ids).await?;
    Ok(Json(
        json!({"roster":roster,"pending_keys":pending_keys,"models":models,"health":health}),
    ))
}
/// The app file's output reservation, which a blank catalog or agent value falls back to.
fn app_output_tokens() -> Option<usize> {
    crate::model_draft::app_defaults()
        .ok()
        .and_then(|defaults| defaults.output_tokens)
}
/// Each draft text model's limits for the catalog page, by entry id: the provider's window, output
/// maximum and cache timeout, and the limits an agent gets from the entry before it sets any
/// of its own.
fn draft_limits(roster: Option<&Roster>) -> Value {
    let output = app_output_tokens();
    let mut models = serde_json::Map::new();
    let text = |entry: &&Entry| entry.capabilities.contains("text");
    for entry in roster
        .into_iter()
        .flat_map(|roster| roster.draft.values())
        .filter(text)
    {
        let provider = entry.transport.provider_id();
        let model = &entry.upstream_model;
        let window = ModelWindow::of(provider, model, &entry.display_name);
        let limits = compaction::limits(
            None,
            &window.clone().with_catalog(Some(&entry.compaction)),
            output,
            &compaction::AgentCompaction::default(),
        );
        models.insert(
            entry.id.clone(),
            json!({"context_tokens":window.context_tokens,
                "full_context_tokens":window.full_context_tokens,"context_source":window.context_source,
                "max_output_tokens":window.max_output_tokens,"max_input_tokens":window.max_input_tokens,"limits":limits,
                "provider_cache_timeout_minutes":providers::cache_timeout_minutes(provider, model)}),
        );
    }
    Value::Object(models)
}
/// The models the host's local models relay serves, with whether each answers, for the
/// catalog's add form. Their addresses and keys stay on the host.
pub async fn local_models<C: RuntimeStorage>(app: &Runtime<'_, C>, identity: Value) -> Api {
    super::administrator(&app, &identity).await?;
    let models = crate::decision::local_models().await.map_err(|_| {
        ApiError(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "Local models relay unavailable".into(),
        )
    })?;
    Ok(Json(json!({ "models": models })))
}
pub async fn history<C: RuntimeStorage>(app: &Runtime<'_, C>, identity: Value) -> Api {
    super::administrator(&app, &identity).await?;
    let roster = app.store.platform_roster().await?.ok_or_else(|| {
        ApiError(
            axum::http::StatusCode::NOT_FOUND,
            "Catalog not saved yet".into(),
        )
    })?;
    Ok(Json(
        json!({"history":roster.history,"published_revision":roster.published_revision}),
    ))
}
pub async fn draft<C: RuntimeStorage>(app: &Runtime<'_, C>, identity: Value, input: Draft) -> Api {
    super::administrator(app, &identity).await?;
    // An entry whose provider file is gone stays; a new one can't name a provider without one.
    let saved = app.store.platform_roster().await?;
    let known = |entry: &Entry| {
        saved
            .as_ref()
            .and_then(|roster| roster.draft.get(&entry.id))
            .is_some_and(|before| before.transport == entry.transport)
    };
    if input
        .entries
        .values()
        .any(|entry| !known(entry) && crate::provider::key_host(entry.transport).is_err())
    {
        return Err(super::bad("This provider has no usable settings file"));
    }
    mutate(
        &app,
        &identity,
        input.expected_revision,
        Mutation::Draft {
            entries: input.entries,
        },
    )
    .await
}
pub async fn publish<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: Value,
    input: Fence,
) -> Api {
    mutate(
        &app,
        &identity,
        input.expected_revision,
        Mutation::Publish { rollback: None },
    )
    .await
}
pub async fn rollback<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: Value,
    input: Rollback,
) -> Api {
    mutate(
        &app,
        &identity,
        input.expected_revision,
        Mutation::Publish {
            rollback: Some(input.revision),
        },
    )
    .await
}
pub async fn credential<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: Value,
    entry_id: String,
    input: KeyUpdate,
) -> Api {
    let _guard = app.gate.lock().await;
    super::administrator(&app, &identity).await?;
    if !webagent_access::valid_id(&entry_id) {
        return Err(super::bad("Invalid catalog entry"));
    }
    let roster = app
        .store
        .platform_roster()
        .await?
        .ok_or_else(|| super::bad("Catalog not saved yet"))?;
    if roster.revision != input.expected_revision {
        return Err(super::conflict("Catalog revision changed"));
    }
    let entry = roster
        .draft
        .get(&entry_id)
        .ok_or_else(|| super::bad("Draft entry not found"))?;
    // A bridge entry's key is the catalog's link secret, never one typed in.
    if !entry.transport.uses_api_key()
        || entry.transport.provider_id().is_bridge()
        || input.api_key.as_ref().is_some_and(|key| {
            key.is_empty() || key.len() > 4096 || !key.bytes().all(|b| b.is_ascii_graphic())
        })
    {
        return Err(super::bad(
            "Invalid credential input or unavailable transport",
        ));
    }
    if input.api_key.is_some() && crate::provider::key_host(entry.transport).is_err() {
        return Err(super::bad("This provider has no usable settings file"));
    }
    app.store
        .platform_credential_set(
            &entry_id,
            input.expected_revision,
            input.api_key.as_deref(),
            identity["_user_id"].as_str().unwrap_or(""),
        )
        .await?;
    Ok(Json(
        json!({"saved":true,"revision":input.expected_revision+1}),
    ))
}
/// `DELETE /admin/models/catalog/entries/{entry_id}/credential/pending`: drop the key waiting
/// for Publish on that entry; the published key keeps serving.
pub async fn credential_pending_clear<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: Value,
    entry_id: String,
    input: Fence,
) -> Api {
    let _guard = app.gate.lock().await;
    super::administrator(app, &identity).await?;
    if !webagent_access::valid_id(&entry_id) {
        return Err(super::bad("Invalid catalog entry"));
    }
    let current = app.store.platform_roster().await?.map_or(0, |r| r.revision);
    if current != input.expected_revision {
        return Err(super::conflict("Catalog revision changed"));
    }
    let cleared = app
        .store
        .platform_pending_clear(
            &entry_id,
            input.expected_revision,
            identity["_user_id"].as_str().unwrap_or(""),
        )
        .await?;
    let revision = input.expected_revision + u64::from(cleared);
    Ok(Json(json!({"cleared":cleared,"revision":revision})))
}
pub async fn validate<C: RuntimeStorage>(app: &Runtime<'_, C>, identity: Value) -> Api {
    super::administrator(&app, &identity).await?;
    let roster = app
        .store
        .platform_roster()
        .await?
        .ok_or_else(|| super::bad("Catalog not saved yet"))?;
    let mut entries = Vec::new();
    for entry in roster.draft.values() {
        let configured = app.store.platform_credential_configured(entry).await?;
        entries.push(json!({"entry_id":entry.id,"configured":configured,
            "warning":if configured {Value::Null} else {json!("Credential not configured")}}));
    }
    Ok(Json(json!({"revision":roster.revision,"entries":entries,
        "provider_acceptance_verified":false})))
}
pub async fn preview<C: RuntimeStorage>(app: &Runtime<'_, C>, identity: Value) -> Api {
    super::administrator(&app, &identity).await?;
    let roster = app
        .store
        .platform_roster()
        .await?
        .ok_or_else(|| super::bad("Catalog not saved yet"))?;
    let published = roster.published().map(|snapshot| &snapshot.entries);
    let mut added = Vec::new();
    let mut changed = Vec::new();
    let mut removed = Vec::new();
    for (id, entry) in &roster.draft {
        match published.and_then(|entries| entries.get(id)) {
            None => added.push(id.clone()),
            Some(old) if old != entry => changed.push(id.clone()),
            _ => {}
        }
    }
    if let Some(entries) = published {
        for id in entries.keys() {
            if !roster.draft.contains_key(id) {
                removed.push(id.clone());
            }
        }
    }
    Ok(Json(
        json!({"revision":roster.revision,"published_revision":roster.published_revision,
        "added_entry_ids":added,"changed_entry_ids":changed,
        "removed_entry_ids":removed,"provider_acceptance_verified":false}),
    ))
}
