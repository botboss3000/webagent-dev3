//! Fixed tokens a signed-in person makes for an outside agent that has no sign-in of its own
//! (docs/outside-agents/tokens.md). One is an ordinary connection with one token that is never
//! renewed, so every check of a connection covers it.
use crate::connections::{ended_now, time};
use crate::consent::{own_sign_in, refused, NO_WAY_IN};
use crate::routes::{uncached, Door};
use crate::store::{connection, end_in, Unstopped};
use crate::tokens::{announce, fixed_token, open_in, open_of, New};
use anyhow::Result;
use axum::extract::{Extension, Path};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use webagent_access::valid_agent_id;
use webagent_app_state::{App, State};
use webagent_host_core::ApiError;
use webagent_outside_agents::{
    client_key, token_client, Address, Basis, ClientFacts, Connection, EndReason, Life, Way, NO_END,
};
use webagent_storage_host::agent_short_names;

/// The ways a token can be made for, the one most apps want first.
const WAYS: [Way; 3] = [Way::McpTools, Way::McpAgent, Way::A2a];
const OFF: &str = "The administrator switched outside agents off.";
const GONE: &str = "Connection not found";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Wanted {
    /// The agent's short name.
    pub agent: String,
    pub way: Way,
    /// What the person calls the app the token is for.
    pub name: String,
    /// None is forever.
    pub seconds: Option<i64>,
    /// None is never.
    pub unused_after: Option<i64>,
}

/// A new token to write down, and the connection it takes the place of.
struct Making<'a> {
    user: &'a str,
    agent: &'a str,
    way: Way,
    client: ClientFacts,
    basis: Basis,
    life: Life,
    replaces: Option<&'a str>,
}

impl Door<'_> {
    /// The ways in through which `person` may make a token for the agent named `name`.
    pub(crate) async fn token_ways(&self, name: &str, person: &str) -> Result<Vec<Way>> {
        let mut open = Vec::new();
        if self.open()?.is_none() || !valid_agent_id(name) {
            return Ok(open);
        }
        if let Some(agent) = agent_short_names::agent_of(&self.store.app_pool, name).await? {
            for way in WAYS {
                if self.stands(person, &agent, way).await?.is_some() {
                    open.push(way);
                }
            }
        }
        Ok(open)
    }

    /// Make the token `sent` for `person`, signed in by `sign_in`. The answer is the only place
    /// that ever holds it.
    pub(crate) async fn create_token(
        &self,
        sent: &Wanted,
        person: &str,
        sign_in: &str,
    ) -> Result<Response> {
        let life = match Life::read(sent.seconds, sent.unused_after) {
            Ok(life) => life,
            Err(text) => return Ok(refused(StatusCode::BAD_REQUEST, text)),
        };
        let Some(client) = token_client(&sent.name, &uuid::Uuid::new_v4().to_string()) else {
            let text = "Give the token a name of 1 to 60 characters.";
            return Ok(refused(StatusCode::BAD_REQUEST, text));
        };
        let agent = if valid_agent_id(&sent.agent) {
            agent_short_names::agent_of(&self.store.app_pool, &sent.agent).await?
        } else {
            None
        };
        let Some(agent) = agent else {
            return Ok(refused(StatusCode::FORBIDDEN, NO_WAY_IN));
        };
        let basis = match self.token_basis(person, sign_in, &agent, sent.way).await? {
            Ok(basis) => basis,
            Err(refusal) => return Ok(refusal),
        };
        self.make(Making {
            user: person,
            agent: &agent,
            way: sent.way,
            client,
            basis,
            life,
            replaces: None,
        })
        .await
    }

    /// A new token in the place of the one of `old`, which stops working in the same moment. The
    /// app keeps its name, its chats and the life that was chosen, counted from now.
    pub(crate) async fn replace_token(&self, old: &Connection, sign_in: &str) -> Result<Response> {
        let (user, agent, way) = (&old.user_id, &old.agent_id, old.way);
        let basis = match self.token_basis(user, sign_in, agent, way).await? {
            Ok(basis) => basis,
            Err(refusal) => return Ok(refusal),
        };
        let life = Life {
            seconds: (old.expires_at != NO_END).then_some(old.expires_at - old.created_at),
            unused_after: old.unused_after,
        };
        self.make(Making {
            user,
            agent,
            way,
            client: old.client.clone(),
            basis,
            life,
            replaces: Some(&old.id),
        })
        .await
    }

    /// The person's present standing, on which the token will rest. The same conditions as for
    /// Allow on the connect page.
    async fn token_basis(
        &self,
        person: &str,
        sign_in: &str,
        agent: &str,
        way: Way,
    ) -> Result<std::result::Result<Basis, Response>> {
        if self.open()?.is_none() {
            return Ok(Err(refused(StatusCode::FORBIDDEN, OFF)));
        }
        let Some(standing) = self.stands(person, agent, way).await? else {
            return Ok(Err(refused(StatusCode::FORBIDDEN, NO_WAY_IN)));
        };
        Ok(
            match self.confirm_first(&standing, person, sign_in).await? {
                Some(refusal) => Err(refusal),
                None => Ok(standing.basis),
            },
        )
    }

    async fn make(&self, making: Making<'_>) -> Result<Response> {
        let Some((settings, origin)) = self.open()? else {
            return Ok(refused(StatusCode::FORBIDDEN, OFF));
        };
        let name = self.short_name(making.agent).await?;
        let address = match making.way {
            Way::A2a => Address::A2a(name),
            // The app's own agent has the general address, which is easier to type.
            Way::McpAgent | Way::McpTools if making.agent == agent_short_names::APP_AGENT => {
                Address::Common
            }
            Way::McpAgent | Way::McpTools => Address::Mcp(name),
        }
        .url(origin);
        let now = self.time();
        let expires_at = making.life.end(now);
        let id = uuid::Uuid::new_v4().to_string();
        let mut tx = self.store.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(old) = making.replaces {
            if !end_in(self.store, &mut tx, old, EndReason::Person, now).await? {
                return Ok(refused(StatusCode::NOT_FOUND, GONE));
            }
        }
        let most = settings.connections_per_person;
        if open_of(&mut tx, making.user, now).await? >= i64::from(most) {
            let text = format!("You already have {most} connections. Cancel one first.");
            return Ok(refused(StatusCode::CONFLICT, &text));
        }
        let new = New {
            id: &id,
            user: making.user,
            agent: making.agent,
            way: making.way,
            expires_at,
            unused_after: making.life.unused_after,
            client_key: client_key(&making.client, ""),
            visitor_proof: None,
            resource: &address,
            client: &making.client,
            basis: &making.basis,
        };
        open_in(self.store, &mut tx, new, now).await?;
        let token = fixed_token(&mut tx, &id, making.user, expires_at, now).await?;
        tx.commit().await?;
        announce(self.store, making.user, now).await;
        Ok(uncached(
            Json(json!({"id": id, "name": making.client.name, "token": token,
                "address": address, "expires_at": shown_end(expires_at)}))
            .into_response(),
        ))
    }
}

/// The end as the pages read it: null for none.
pub(crate) fn shown_end(expires_at: i64) -> Option<i64> {
    (expires_at != NO_END).then_some(expires_at)
}

fn who(identity: &Value) -> Result<(&str, &str), ApiError> {
    own_sign_in(identity)?;
    let text = |name: &str| identity[name].as_str().unwrap_or_default();
    Ok((text("_user_id"), text("_auth_key")))
}

pub(crate) async fn ways(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(agent): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let (person, _) = who(&identity)?;
    let ways = Door::live(&app).token_ways(&agent, person).await?;
    Ok(Json(json!({"ways": ways})))
}

pub(crate) async fn create(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(sent): Json<Wanted>,
) -> Result<Response, ApiError> {
    let (person, sign_in) = who(&identity)?;
    Ok(Door::live(&app)
        .create_token(&sent, person, sign_in)
        .await?)
}

pub(crate) async fn replace(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let (person, sign_in) = who(&identity)?;
    let found = connection(&app.store, &id).await?.filter(|found| {
        found.user_id == person && found.client.by_token() && found.ended.is_none()
    });
    let Some(old) = found.filter(|found| time().is_ok_and(|now| found.over(now).is_none())) else {
        return Ok(refused(StatusCode::NOT_FOUND, GONE));
    };
    let answer = Door::live(&app).replace_token(&old, sign_in).await?;
    if answer.status().is_success() {
        // The old token may have leaked, so what it left running stops too.
        ended_now(&app, Unstopped::by(old, EndReason::Person)).await;
    }
    Ok(answer)
}
