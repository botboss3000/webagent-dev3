//! The Shop's settings routes: the agent's owner or an operator connects, changes, tests and
//! removes the agent's one shop. Nobody can read the secret back; every change records who
//! made it (docs/shop.md).
use axum::extract::{DefaultBodyLimit, Extension, Path};
use axum::routing::{get, post};
use axum::{http::StatusCode, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use webagent_access::identity::CredentialKind;
use webagent_access::Principal;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_accounts_host::AccountsStore;
use webagent_app_state::{App, State};
use webagent_host_core::{bad, conflict, Api, ApiError, StoreCore};
use webagent_shop::connection::{self, Catalog, Connection, Secret};
use webagent_shop::{storage, Kind};
use webagent_store_host::Store;

/// The largest settings request.
const MAX_BODY: usize = 16 * 1024;

/// The routes, mounted under `/api/v3` for signed-in callers.
pub fn router() -> Router<App> {
    Router::new()
        .route("/agents/{id}/shop", get(read).put(save).delete(remove))
        .route("/agents/{id}/shop/test", post(test))
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

fn denied() -> ApiError {
    ApiError(StatusCode::FORBIDDEN, "Shop settings unavailable".into())
}

/// The caller, when they may change this agent's shop now: a person's own sign-in (never an
/// outside agent, a widget, a handover page or an agent's browser, since a secret is entered
/// here), an active account, and the agent's owner or one of its operators.
pub(crate) async fn manager(
    store: &Store,
    identity: &Value,
    agent: &str,
) -> Result<String, ApiError> {
    webagent_app_state::person_only(identity)?;
    if CredentialKind::restricted_document(identity) {
        return Err(denied());
    }
    let caller = identity["_user_id"].as_str().ok_or_else(denied)?;
    let account = store
        .account_by_id(caller)
        .await
        .map_err(|_| denied())?
        .ok_or_else(denied)?;
    if !Principal::from_account(&account).is_ok_and(|principal| principal.active()) {
        return Err(denied());
    }
    let rights = store
        .agent_authority(caller, agent)
        .await
        .map_err(|_| denied())?;
    if rights["can_manage"] != true {
        return Err(denied());
    }
    Ok(caller.to_owned())
}

async fn read(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(agent): Path<String>,
) -> Api {
    manager(&app.store, &identity, &agent).await?;
    let agent_store = app.store.for_agent(&agent).await?;
    let catalog = storage::catalog(&agent_store, &agent).await?;
    Ok(Json(connection::projection(&catalog, true)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    kind: Kind,
    address: String,
    enabled: bool,
    #[serde(default)]
    offered_codes: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveBody {
    expected_revision: u64,
    connection: Settings,
    /// Shopify only: the owner's app's client id and secret, both or neither.
    #[serde(default)]
    client_id: Option<String>,
    #[serde(default)]
    client_secret: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RevisionBody {
    expected_revision: u64,
}

fn plain(text: &str, most: usize) -> bool {
    !text.is_empty()
        && text.len() <= most
        && !text.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// Whether running chats must stop: they may be using a shop, address or secret that is gone.
/// Every tool call reads the connection fresh, so other changes (codes, switching on) need none.
fn stops_runs(before: Option<&Connection>, after: Option<&Connection>) -> bool {
    match (before, after) {
        (None, _) => false,
        (Some(_), None) => true,
        (Some(old), Some(new)) => {
            old.kind != new.kind
                || old.host != new.host
                || old.credential_ref != new.credential_ref
                || (old.enabled && !new.enabled)
        }
    }
}

async fn save(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(agent): Path<String>,
    Json(body): Json<SaveBody>,
) -> Api {
    let actor = manager(&app.store, &identity, &agent).await?;
    let kind = body.connection.kind;
    let host = connection::host_for(kind, &body.connection.address).map_err(bad)?;
    let offered_codes = connection::codes(&body.connection.offered_codes).map_err(bad)?;
    let new_secret = match (kind, body.client_id, body.client_secret) {
        (_, None, None) => None,
        // Shopify: the app's client id and secret. WooCommerce: an optional read-only REST
        // API key (consumer key and secret), used only for order look-ups.
        (_, Some(id), Some(secret)) if plain(&id, 200) && plain(&secret, 500) => Some((
            webagent_host_core::uuid(),
            Secret {
                agent_id: agent.clone(),
                kind,
                host: host.clone(),
                client_id: id,
                client_secret: secret,
            },
        )),
        (Kind::Shopify, _, _) => {
            return Err(bad("Give the Shopify app's client ID and secret together."))
        }
        (Kind::Woocommerce, _, _) => return Err(bad(
            "Give the WooCommerce REST API consumer key and secret together, or leave both empty.",
        )),
    };
    let agent_store = app.store.for_agent(&agent).await?;
    let before = storage::catalog(&agent_store, &agent).await?;
    let keeps_secret = before
        .connection
        .as_ref()
        .is_some_and(|old| old.kind == kind && old.host == host && !old.credential_ref.is_empty());
    if kind == Kind::Shopify && new_secret.is_none() && !keeps_secret {
        return Err(bad(
            "Shopify needs the app's client ID and secret for this address.",
        ));
    }
    let wanted = Connection {
        kind,
        host,
        enabled: body.connection.enabled,
        offered_codes,
        credential_ref: String::new(),
        updated_by: String::new(),
        updated_at: 0,
    };
    let app_store: &StoreCore = &app.store;
    let change = storage::Change {
        actor,
        expected_revision: body.expected_revision,
        connection: Some(wanted),
        new_secret,
        now: webagent_host_core::now(),
    };
    let (catalog, _) = storage::change(&agent_store, app_store, &agent, change)
        .await?
        .map_err(|reason| {
            if reason.starts_with("The connection changed") {
                conflict(reason)
            } else {
                bad(reason)
            }
        })?;
    stop_if_needed(&app, &agent, &before, &catalog).await?;
    Ok(Json(connection::projection(&catalog, true)))
}

async fn stop_if_needed(
    app: &App,
    agent: &str,
    before: &Catalog,
    after: &Catalog,
) -> Result<(), ApiError> {
    if stops_runs(before.connection.as_ref(), after.connection.as_ref()) {
        webagent_app_runs::stop_agent_runs(app, agent, "this agent's shop connection changed")
            .await?;
    }
    Ok(())
}

async fn remove(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(agent): Path<String>,
    Json(body): Json<RevisionBody>,
) -> Api {
    let actor = manager(&app.store, &identity, &agent).await?;
    let agent_store = app.store.for_agent(&agent).await?;
    let before = storage::catalog(&agent_store, &agent).await?;
    let app_store: &StoreCore = &app.store;
    let change = storage::Change {
        actor,
        expected_revision: body.expected_revision,
        connection: None,
        new_secret: None,
        now: webagent_host_core::now(),
    };
    let (catalog, _) = storage::change(&agent_store, app_store, &agent, change)
        .await?
        .map_err(conflict)?;
    stop_if_needed(&app, &agent, &before, &catalog).await?;
    Ok(Json(connection::projection(&catalog, true)))
}

/// Ask the shop for one product (and, for Shopify, whether discounts can be read) with the
/// stored connection, even while it is switched off.
async fn test(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(agent): Path<String>,
) -> Api {
    manager(&app.store, &identity, &agent).await?;
    let agent_store = app.store.for_agent(&agent).await?;
    let app_store: &StoreCore = &app.store;
    let Some((_, shop)) = storage::usable(&agent_store, app_store, &agent, true).await? else {
        return Ok(Json(
            json!({"ok": false, "message": "No complete shop connection is saved."}),
        ));
    };
    let tested = tokio::time::timeout(
        webagent_shop::CALL_LIMIT,
        webagent_shop::test(&webagent_shop::Web, &shop),
    )
    .await;
    Ok(Json(match tested {
        Ok(Ok(())) => json!({"ok": true, "message": "The shop answered with its products."}),
        Ok(Err(problem)) => json!({"ok": false, "message": problem.to_string()}),
        Err(_) => json!({"ok": false, "message": "The shop did not answer in time."}),
    }))
}

#[cfg(test)]
mod tests;
