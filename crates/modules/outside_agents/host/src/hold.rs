//! Stop and "Let it continue" (docs/outside-agents.md): a person's Stop holds the whole client,
//! whatever chat, way or connection it uses next, until the person lets it go on.
use crate::store::connection;
use anyhow::Result;
use axum::extract::{Extension, Path};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqliteConnection;
use webagent_app_state::App;
use webagent_host_core::{digest, ApiError};
use webagent_outside_agents::{hex, Connection};
use webagent_person_requests::hold::{hold, holding, release, standing, stored, Hold};
use webagent_storage_host::StorageStore;

/// The name under which `connection`'s client is held in the person's own database. It stays
/// the same when the client connects again. `None` when the connection is gone.
pub(crate) async fn hold_key(
    store: &StorageStore,
    connection: &Connection,
) -> Result<Option<String>> {
    let client: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT client_key FROM outside_connections WHERE id=?")
            .bind(&connection.id)
            .fetch_optional(&store.app_pool)
            .await?;
    Ok(client.map(|client| digest(&json!([connection.agent_id, hex(&client)]))))
}

/// Connection `id` when it belongs to the person of `store` and to `agent`.
async fn own(store: &StorageStore, agent: &str, id: &str) -> Result<Option<Connection>> {
    let found = connection(store, id).await?;
    Ok(found.filter(|c| c.user_id == store.current_user_id() && c.agent_id == agent))
}

fn agent_of(chat: &Value) -> &str {
    chat["agent_id"].as_str().unwrap_or("shared_default")
}

/// The person of `store` stopped the outside agent of chat `sid`, whose record is `chat`: hold
/// it. `running` are the connections of the chat's unfinished runs, as a chat outlives the
/// connection it began with. Returns every connection whose work has to stop.
pub async fn stopped(
    store: &StorageStore,
    sid: &str,
    chat: &Value,
    running: Vec<String>,
) -> Result<Vec<String>> {
    let first = chat["outside_agent"]["connection_id"].as_str();
    let mut stop = running;
    stop.extend(first.map(str::to_owned));
    for id in stop.clone() {
        let Some(connection) = own(store, agent_of(chat), &id).await? else {
            continue;
        };
        if let Some(key) = hold_key(store, &connection).await? {
            let outside = json!({"connection_id":id,"way":connection.way.as_str()});
            hold(store, &key, sid, &outside).await?;
        }
        let same: Vec<String> = sqlx::query_scalar(
            "SELECT o.id FROM outside_connections c JOIN outside_connections o \
             ON o.user_id=c.user_id AND o.agent_id=c.agent_id AND o.client_key=c.client_key \
             WHERE c.id=?",
        )
        .bind(&id)
        .fetch_all(&store.app_pool)
        .await?;
        stop.extend(same);
    }
    stop.sort();
    stop.dedup();
    Ok(stop)
}

/// The waiting request that holds `connection`'s client, for the start of work through it. `tx`
/// is the transaction in the person's database that stores the work, so none slips in beside a
/// Stop. `store` is the person's.
pub async fn held(
    store: &StorageStore,
    tx: &mut SqliteConnection,
    connection: &Connection,
) -> Result<Option<String>> {
    match hold_key(store, connection).await? {
        Some(key) => holding(tx, &key).await,
        None => Ok(None),
    }
}

/// Whether `held` stops the client of chat `sid`.
async fn holds(store: &StorageStore, sid: &str, chat: &Value, held: &Hold) -> Result<bool> {
    if held.session_id == sid {
        return Ok(true);
    }
    let Some(id) = chat["outside_agent"]["connection_id"].as_str() else {
        return Ok(false);
    };
    let Some(connection) = own(store, agent_of(chat), id).await? else {
        return Ok(false);
    };
    Ok(hold_key(store, &connection).await?.as_deref() == Some(held.key.as_str()))
}

/// The request that holds the outside agent of chat `sid`, for the chat's "Let it continue".
pub async fn held_in(store: &StorageStore, sid: &str, chat: &Value) -> Result<Option<String>> {
    for held in standing(store).await? {
        if holds(store, sid, chat, &held).await? {
            return Ok(Some(held.request_id));
        }
    }
    Ok(None)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Continue {
    request_id: String,
}

/// The person lets the client go on. A chat that is not theirs, not an outside agent's or not
/// of this client answers like one that does not exist. Pressed again, it says the same.
pub(crate) async fn continue_client(
    // The app in this person's name; `State` holds the main administrator's.
    Extension(app): Extension<App>,
    Path(sid): Path<String>,
    Json(sent): Json<Continue>,
) -> Result<Json<Value>, ApiError> {
    app.person_only()?;
    let unknown = || ApiError(StatusCode::NOT_FOUND, "Session not found".into());
    // The person's own database: another person's chat is not in it.
    let store = &app.store;
    let chat = store
        .get(&webagent_host_core::key("session", &sid))
        .await?
        .filter(|chat| {
            chat["outside_agent"].is_object()
                && chat["status"] != "deleted"
                && chat["designer_hidden"] != true
        })
        .ok_or_else(unknown)?;
    let (held, stands) = stored(store, &sent.request_id).await?.ok_or_else(unknown)?;
    if !holds(store, &sid, &chat, &held).await? {
        return Err(unknown());
    }
    if stands {
        release(store, &held.request_id).await?;
    }
    Ok(Json(json!({"state":"completed"})))
}

#[cfg(test)]
#[path = "hold_tests.rs"]
mod tests;
