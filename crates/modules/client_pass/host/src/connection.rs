//! The owner's card "Sign-in from your website": on or off, the keys, and what was refused.
//! Operators are refused: whoever holds a key can come in as any of the client's people.
use crate::identify::TOO_MANY;
use crate::{limits, seconds};
use appcore_client_pass::Refusal;
use axum::extract::{DefaultBodyLimit, Path};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use webagent_access::Principal;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_accounts::client_connections::NotChanged;
use webagent_accounts::groups::AccountsId;
use webagent_accounts_host::group_accounts::GroupAccounts;
use webagent_accounts_host::AccountsStore;
use webagent_app_state::{App, State};
use webagent_host_core::{bad, conflict, now, Api, ApiError};

const MAX_BODY: usize = 4 * 1024;

/// Signed-in routes; no widget, outside agent or agent's browser reaches them
/// (`credential_routes.rs`).
pub fn router() -> Router<App> {
    Router::new()
        .route("/agents/{id}/client-pass", get(read).put(switch))
        .route("/agents/{id}/client-pass/keys", post(add_key))
        .route("/agents/{id}/client-pass/keys/{kid}", delete(remove_key))
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

fn denied() -> ApiError {
    ApiError(
        StatusCode::FORBIDDEN,
        "Only the agent's owner can set up sign-in from a website".into(),
    )
}

/// The agent's owner or an administrator; returns the owner.
async fn owner_only(app: &App, identity: &Value, agent: &str) -> Result<String, ApiError> {
    let user = identity["_user_id"].as_str().ok_or_else(denied)?;
    let account = app.store.account_by_id(user).await?.ok_or_else(denied)?;
    let caller = Principal::from_account(&account)?;
    let rights = app
        .store
        .agent_authority(user, agent)
        .await
        .map_err(|_| denied())?;
    let owner = rights["owner_id"].as_str().ok_or_else(denied)?;
    let may = caller.administrator() || (caller.active() && owner == user);
    if !may || rights["blocked"] == true {
        return Err(denied());
    }
    Ok(owner.to_owned())
}

async fn group_of(app: &App, agent: &str) -> Result<AccountsId, ApiError> {
    app.store
        .accounts_id_of_agent(agent)
        .await?
        .ok_or_else(denied)
}

/// The accounts of `agent`, when it has its own.
async fn own_accounts<'a>(app: &'a App, agent: &str) -> Result<GroupAccounts<'a>, ApiError> {
    let group = group_of(app, agent).await?;
    if group.is_app() {
        return Err(conflict("Give this agent its own accounts first"));
    }
    Ok(GroupAccounts::open(&app.store, group).await?)
}

fn refused(reason: NotChanged) -> ApiError {
    match reason {
        NotChanged::Revision => conflict("This changed meanwhile; reload the page"),
        NotChanged::TooManyKeys => conflict("There are two keys already. Remove one first"),
        NotChanged::UnknownKey => ApiError(
            StatusCode::NOT_FOUND,
            "This key does not exist any more".into(),
        ),
        NotChanged::NoKey => conflict("Make a key first"),
    }
}

fn explained(reason: &str) -> &'static str {
    if reason == TOO_MANY {
        return "Too many sign-ins in a short time, or too many new people today.";
    }
    Refusal::ALL
        .into_iter()
        .find(|refusal| refusal.code() == reason)
        .map_or("Not accepted.", Refusal::explain)
}

async fn read(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    let owner = owner_only(&app, &identity, &id).await?;
    let group = group_of(&app, &id).await?;
    if group.is_app() {
        // Whether the page may say "give it its own accounts first".
        let policy = app.store.read_access_policy()?;
        let possible = policy["client_accounts"]["enabled"] == true;
        return Ok(Json(json!({"accounts": "app", "own_possible": possible})));
    }
    let accounts = GroupAccounts::open(&app.store, group.clone()).await?;
    let repository = accounts.repository();
    let mut answer = json!({"accounts": "own", "enabled": false, "revision": 0, "keys": [],
        "refused": [], "agents": agents_of(&app, &owner, &id, &group).await?,
        "max_lifetime_seconds": limits(&app)?.max_lifetime_seconds});
    if let Some(connection) = repository.client_connection().await? {
        let keys = repository.connection_keys(&connection.id).await?;
        let refusals = repository
            .refused_sign_ins(&connection.id, seconds(now()))
            .await?;
        answer["enabled"] = json!(connection.enabled);
        answer["revision"] = json!(connection.revision);
        answer["restored_at"] = json!(connection.restored_at);
        answer["connection_id"] = json!(connection.id);
        answer["keys"] = keys
            .iter()
            .map(|key| {
                json!({"kid": key.kid, "created_at": key.created_at,
                    "last_used_at": key.last_used_at})
            })
            .collect();
        answer["refused"] = refusals
            .iter()
            .map(|entry| {
                json!({"reason": entry.reason, "explanation": explained(&entry.reason),
                    "origin": entry.origin, "kid": entry.kid, "first_at": entry.first_at,
                    "last_at": entry.last_at, "repeats": entry.repeats})
            })
            .collect();
    }
    Ok(Json(answer))
}

/// The owner's other agents with the same accounts: their website chats let the same people in.
/// One that cannot be read is listed with `known: false`, never left out.
async fn agents_of(
    app: &App,
    owner: &str,
    agent: &str,
    group: &AccountsId,
) -> anyhow::Result<Value> {
    let ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM agent_directory WHERE owner_id=? AND id<>? ORDER BY id")
            .bind(owner)
            .bind(agent)
            .fetch_all(&app.store.app_pool)
            .await?;
    let mut agents = Vec::new();
    for id in ids {
        let found = async {
            let used = app.store.accounts_id_of_agent(&id).await?;
            let view = app.store.for_agent(&id).await?;
            let name: String = sqlx::query_scalar("SELECT name FROM agents WHERE id=?")
                .bind(&id)
                .fetch_one(&view.agent_pool)
                .await?;
            anyhow::Ok((used, name))
        };
        match found.await {
            Ok((used, name)) if used.as_ref() == Some(group) => {
                agents.push(json!({"id": id, "name": name, "known": true}));
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%error, "An agent's accounts could not be read");
                agents.push(json!({"id": id, "known": false}));
            }
        }
    }
    Ok(json!(agents))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Switch {
    expected_revision: i64,
    enabled: bool,
}

async fn switch(
    state: State<App>,
    identity: Extension<Value>,
    id: Path<String>,
    Json(body): Json<Switch>,
) -> Api {
    {
        let app = &state.0;
        owner_only(app, &identity, &id).await?;
        own_accounts(app, &id)
            .await?
            .repository()
            .switch_connection(body.enabled, body.expected_revision, seconds(now()))
            .await?
            .map_err(refused)?;
    }
    read(state, identity, id).await
}

/// The one answer that holds the secret.
async fn add_key(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    owner_only(&app, &identity, &id).await?;
    let key = own_accounts(&app, &id)
        .await?
        .repository()
        .add_connection_key(seconds(now()))
        .await?
        .map_err(refused)?;
    let secret = std::str::from_utf8(key.secret().expose())
        .map_err(|_| bad("The key could not be shown; remove it and make another"))?;
    let mut answer = Json(
        json!({"connection_id": key.connection_id(), "kid": key.id(),
        "secret": secret}),
    )
    .into_response();
    answer
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(answer)
}

async fn remove_key(
    state: State<App>,
    identity: Extension<Value>,
    Path((id, kid)): Path<(String, String)>,
) -> Api {
    {
        let app = &state.0;
        owner_only(app, &identity, &id).await?;
        own_accounts(app, &id)
            .await?
            .repository()
            .remove_connection_key(&kid, seconds(now()))
            .await?
            .map_err(refused)?;
    }
    read(state, identity, Path(id)).await
}
