//! The person's own list of connected outside agents, Cancel, and stopping what an ended
//! connection left going (docs/outside-agents/access.md, section 10).
use crate::consent::own_sign_in;
use crate::hold::hold_key;
use crate::standing::standing;
use crate::store::{connection, connection_of, end, mark_stopped, unstopped, Unstopped};
use anyhow::Result;
use axum::extract::{Extension, Path};
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};
use std::collections::HashMap;
use webagent_access::outside_access::Settings;
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore};
use webagent_accounts_host::AccountsStore;
use webagent_app_runs::{stop_connection_runs, stop_session_runs, UNFINISHED};
use webagent_app_state::App;
use webagent_host_core::ApiError;
use webagent_outside_agents::{EndReason, Pause, Standing};
use webagent_person_requests::{close_panel, hold, requests, Outcome};
use webagent_store_host::{store::StoreExt, Store};

/// Connections listed at most, the newest first.
const LISTED: usize = 100;

fn time() -> Result<i64> {
    Ok(i64::try_from(webagent_host_core::now())?)
}

/// The open and paused connections of the person of `store`. Reading them ends those whose basis
/// is gone, as any use of them would.
pub(crate) async fn listed(store: &Store, now: i64) -> Result<Value> {
    let user = store.current_user_id();
    let rows = sqlx::query(
        "SELECT * FROM outside_connections WHERE user_id=? AND ended_at IS NULL AND expires_at>? \
         ORDER BY created_at DESC,rowid DESC LIMIT ?",
    )
    .bind(user)
    .bind(now)
    .bind(i64::try_from(LISTED + 1)?)
    .fetch_all(&store.app_pool)
    .await?;
    let holds: HashMap<String, hold::Hold> = hold::standing(store)
        .await?
        .into_iter()
        .map(|hold| (hold.key.clone(), hold))
        .collect();
    let mut connections = Vec::new();
    for row in rows.iter().take(LISTED) {
        let connection = connection_of(store, row)?;
        let paused = match standing(store, connection.clone(), now).await? {
            Standing::Open(_) => None,
            Standing::Paused(pause) => Some(pause),
            Standing::Ended(_) => continue,
        };
        // An agent the person may not use now has no name here.
        let agent_name = if paused == Some(Pause::NoAccess) {
            None
        } else {
            agent_name(store, user, &connection.agent_id).await?
        };
        let held = hold_key(store, &connection)
            .await?
            .and_then(|key| holds.get(&key))
            .map(|hold| json!({"session_id":hold.session_id,"request_id":hold.request_id}));
        connections.push(json!({
            "id": connection.id,
            "name": connection.client.name,
            "host": connection.client.host,
            "checked": connection.client.checked,
            "agent_name": agent_name,
            "way": connection.way,
            "created_at": connection.created_at,
            "last_used_at": connection.last_used_at,
            "expires_at": connection.expires_at,
            "paused": paused,
            "held": held,
        }));
    }
    Ok(json!({
        "available": Settings::live(&store.read_access_policy()?).enabled,
        "more": rows.len() > LISTED,
        "connections": connections,
    }))
}

/// The name of `agent` while `user` may use it. Asked for itself, because the app-wide switch
/// pauses a connection before anything else is looked at.
async fn agent_name(store: &Store, user: &str, agent: &str) -> Result<Option<String>> {
    let admitted = store.live_access(user, agent).await;
    if !admitted.is_ok_and(|access| access.admitted()) {
        return Ok(None);
    }
    let view = store.for_agent(agent).await?;
    Ok(sqlx::query_scalar("SELECT name FROM agents WHERE id=?")
        .bind(agent)
        .fetch_optional(&view.agent_pool)
        .await?)
}

pub(crate) async fn list(
    // The app in this person's name; `State` holds the main administrator's.
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
) -> Result<Json<Value>, ApiError> {
    own_sign_in(&identity)?;
    Ok(Json(listed(&app.store, time()?).await?))
}

/// End one connection of the person for good. One that ended meanwhile answers the same;
/// somebody else's answers like one that does not exist. `stopping`: it can start nothing any
/// more, but its running work could not be stopped yet, and the minute pass tries again.
pub(crate) async fn cancel(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    own_sign_in(&identity)?;
    let user = app.store.current_user_id();
    let found = connection(&app.store, &id).await?;
    let Some(found) = found.filter(|connection| connection.user_id == user) else {
        let error = "Connection not found";
        return Err(ApiError(StatusCode::NOT_FOUND, error.into()));
    };
    let mut stopping = false;
    if end(&app.store, &id, EndReason::Person, time()?).await? {
        let ended = Unstopped {
            id,
            line_id: found.line_id,
            user_id: found.user_id,
            end_reason: EndReason::Person.as_str().into(),
        };
        if let Err(error) = stop_work(&app, &ended).await {
            tracing::warn!(error = %error.1, "Work of a cancelled connection is not stopped yet");
            stopping = true;
        }
        // Closing what its chats hold open can wait seconds for the host or the tool worker.
        tokio::spawn(async move { finish(&app, &ended).await });
    }
    Ok(Json(json!({"ended": true, "stopping": stopping})))
}

/// Stop the work of every connection that ended, whatever ended it, also when a restart cut its
/// Cancel off. One that fails is tried again at the next pass and holds up no other.
pub async fn stop_ended(app: &App) -> Result<()> {
    for ended in unstopped(&app.store).await? {
        if app.store.account_by_id(&ended.user_id).await?.is_none() {
            // The account's data went with it.
            mark_stopped(&app.store, &ended.id, time()?).await?;
            continue;
        }
        finish(app, &ended).await;
    }
    Ok(())
}

async fn finish(app: &App, ended: &Unstopped) {
    let done = async {
        let caller = stop_work(app, ended).await?;
        close_chats(&caller, ended).await?;
        mark_stopped(&app.store, &ended.id, time()?).await?;
        Ok::<_, ApiError>(())
    };
    if let Err(error) = done.await {
        tracing::warn!(error = %error.1, "Work of an ended connection is not stopped yet");
    }
}

/// Cancel the unfinished runs of an ended connection and what they ask the person for. Returns
/// the app in the person's name. The caller holds no App.gate.
async fn stop_work(app: &App, ended: &Unstopped) -> Result<App, ApiError> {
    let mut caller = app.clone();
    caller.store = app.store.for_user(&ended.user_id).await?;
    let cause = if ended.end_reason == EndReason::Person.as_str() {
        "The person cancelled the connection of this outside agent"
    } else {
        "The connection of this outside agent ended"
    };
    stop_connection_runs(&caller, std::slice::from_ref(&ended.id), cause).await?;
    let taken_back = requests::end_for_connection(&caller.store, &ended.id).await?;
    for asked in taken_back.chunk_by(|one, next| one.0 == next.0) {
        let chat = &asked[0].0;
        let ids: Vec<String> = asked.iter().map(|(_, id)| id.clone()).collect();
        let note = "The connection of the outside agent ended, so its question was closed.";
        // A chat deleted meanwhile shows nothing; it must not hold up the rest.
        if let Err(error) = close_on_screen(&caller.store, chat, &ids, note).await {
            tracing::warn!(%error, "A question of an ended connection is not closed");
        }
    }
    let kind = webagent_engine::wake::Kind::Run;
    webagent_engine::wake::notify_account(&app.control_dir, &ended.user_id, kind).await;
    Ok(caller)
}

/// Close requests `asked` of chat `chat`, which were taken back, on the person's screen. One that
/// they answered first keeps its answer. `note` tells the agent of a closed question.
pub async fn close_on_screen(
    store: &Store,
    chat: &str,
    asked: &[String],
    note: &str,
) -> Result<()> {
    for id in asked {
        close_panel(store, chat, id, &Outcome::Closed).await?;
    }
    for card in store.base_chat_components(chat).await? {
        let id = card["component"]["id"].as_str().unwrap_or_default();
        let revision = card["revision"].as_u64().unwrap_or_default();
        if asked.contains(&requests::form_row(chat, id, revision)) {
            store
                .base_component_settle(chat, id, &Value::Null, note)
                .await?;
        }
    }
    Ok(())
}

/// Close the terminals, browser and host jobs of the chats the connection's client had here,
/// unless another connection of the same line still uses them. A chat where the person has work
/// of their own keeps them: they belong to the whole chat.
async fn close_chats(caller: &App, ended: &Unstopped) -> Result<(), ApiError> {
    let still_used: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM outside_connections \
         WHERE user_id=? AND line_id=? AND ended_at IS NULL AND expires_at>?)",
    )
    .bind(&ended.user_id)
    .bind(&ended.line_id)
    .bind(time()?)
    .fetch_one(&caller.store.app_pool)
    .await
    .map_err(anyhow::Error::from)?;
    if still_used {
        return Ok(());
    }
    let mut result = Ok(());
    for chat in caller.store.list("session:").await? {
        let of_line = |mark: &str| chat[mark]["line_id"] == ended.line_id.as_str();
        let Some(sid) = chat["id"].as_str() else {
            continue;
        };
        if !(of_line("outside_agent") || of_line("outside_origin")) || chat["status"] == "deleted" {
            continue;
        }
        let working = caller.store.session_runs_with_status(sid, UNFINISHED);
        if !working.await?.is_empty() {
            continue;
        }
        if let Err(error) = stop_session_runs(caller, sid).await {
            result = Err(error);
        }
    }
    result
}
