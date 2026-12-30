//! Model health controls: Check now and Clear, with owner and administrator authority.
use super::selection::principal;
use super::{administrator, bad, Api, ApiError, Error};
use crate::catalog_switch::covers;
use crate::{health, model_selection::Catalog, runtime::Runtime, storage::RuntimeStorage};
use axum::{http::StatusCode, Json};
use serde::Deserialize;
use serde_json::{json, Value};

/// One health control request. `catalog` selects the admin Model Catalog page; `agent_id`
/// selects an agent's Models page; neither selects the caller's own Models page.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub entry_id: String,
    #[serde(default)]
    pub agent_id: Option<String>,
    #[serde(default)]
    pub catalog: bool,
}

/// What a check of a model for administrators only answers everybody else.
pub const CLOSED: &str = "This model isn't available for this account";

fn forbidden() -> Error {
    ApiError(StatusCode::FORBIDDEN, "Not allowed".into())
}

async fn resolve<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: &Value,
    input: &Request,
) -> Result<(String, String), ApiError> {
    let caller = principal(app, identity).await?;
    if input.catalog {
        administrator(app, identity).await?;
        let roster = app.store.platform_roster().await?;
        if roster
            .as_ref()
            .is_none_or(|roster| !roster.draft.contains_key(&input.entry_id))
        {
            return Err(bad("Model not found"));
        }
        return Ok((health::admin_entry_target(&input.entry_id), String::new()));
    }
    let agent = input.agent_id.as_deref();
    let catalog: Catalog = if let Some(agent) = agent {
        super::selection::authority(app, identity, agent, false).await?;
        app.store.agent_model_catalog(agent).await?
    } else {
        let own = app.store.model_catalog_of(&caller.user_id).await?;
        if own
            .entries
            .get(&input.entry_id)
            .is_none_or(|entry| entry.owner_id != caller.user_id)
        {
            return Err(bad("Model not found"));
        }
        own
    };
    let entry = catalog
        .entries
        .get(&input.entry_id)
        .ok_or_else(|| bad("Model not found"))?;
    // A catalog row refused by the owner's plan or credit is not model health: no probe starts.
    if let Some(agent) = agent {
        let access = app.store.live_access(&caller.user_id, agent).await.ok();
        if access
            .as_ref()
            .is_some_and(|access| !access.owner_catalog.allowed)
            && catalog
                .platform_sources
                .get(&input.entry_id)
                .is_some_and(|pin| covers(&pin.entry.transport))
        {
            return Err(bad("This model is unavailable on your plan"));
        }
        if super::selection::closed_entries(app, access.as_ref(), &catalog)
            .await?
            .contains(&input.entry_id)
        {
            return Err(bad(CLOSED));
        }
    }
    Ok((
        health::entry_target(entry, &catalog),
        entry.owner_id.clone(),
    ))
}

/// `POST /models/health/check`: ask for one probe of a model now. Anyone who can read the
/// model's page may check it. The model stays inactive until the probe succeeds.
pub async fn check<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: Value,
    input: Request,
) -> Api {
    let caller = principal(app, &identity).await?;
    let (target, _) = resolve(app, &identity, &input).await?;
    app.store
        .request_model_probe(&target, &caller.user_id, health::now())
        .await?;
    Ok(Json(
        json!({"requested": true, "checking": true, "target": target}),
    ))
}

/// `POST /models/health/clear`: clear an inactive record and ask for one probe at once. Only
/// the connection owner may clear an own model; catalog models need an administrator.
pub async fn clear<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: Value,
    input: Request,
) -> Api {
    let caller = principal(app, &identity).await?;
    let (target, owner) = resolve(app, &identity, &input).await?;
    if !input.catalog && (owner.is_empty() || owner != caller.user_id) {
        return Err(forbidden());
    }
    let clean = app
        .store
        .clear_model_health(&target)
        .await
        .map_err(Error::from);
    if input.catalog {
        let roster = app.store.platform_roster().await?;
        if roster.is_none() {
            return Err(bad("Model not found"));
        }
    }
    clean?;
    app.store
        .request_model_probe(&target, &caller.user_id, health::now())
        .await?;
    Ok(Json(
        json!({"cleared": true, "checking": true, "target": target}),
    ))
}
