//! Agents by name: the search on the connect page, and the short name in a shared chat link.
//! Somebody who is not signed in finds only agents whose owner allows it and that take visitors;
//! a signed-in person also their own.
use crate::consent::{refused, signed_in};
use crate::handover::own_page;
use crate::routes::{failed, not_found, uncached, Door};
use anyhow::Result;
use axum::extract::{ConnectInfo, Extension, Path};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_app_access::account_authentication::throttle_source;
use webagent_app_state::{App, State};
use webagent_host_core::ApiError;
use webagent_outside_agents::Address;
use webagent_storage_host::agent_short_names::{self, search};

/// Agents one answer shows.
const SHOWN: usize = 8;
/// Agents looked at for one answer: for a signed-in person each costs a read of its database,
/// as in the list of agents.
const LOOKED_AT: i64 = 500;
/// Letters a signed-out search needs.
const LETTERS: usize = 2;
const LONGEST: usize = 100;
/// Searches and look-ups of one address in a minute; the page searches while somebody types.
const PER_MINUTE: u32 = 60;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Search {
    search: String,
}

impl Door<'_> {
    /// The agents named like `text` that `person`, or a visitor, may connect an app to now.
    pub(crate) async fn find(&self, text: &str, person: Option<&str>) -> Result<Vec<Value>> {
        let text = text.trim();
        if text.chars().count() > LONGEST || (person.is_none() && text.chars().count() < LETTERS) {
            return Ok(Vec::new());
        }
        let (mut own, mut others) = (Vec::new(), Vec::new());
        for one in search(&self.store.app_pool, text, person, LOOKED_AT).await? {
            // An agent that cannot be asked (a stopped one) is nobody's here.
            let yours = one.owned
                || match person {
                    Some(user) => self
                        .store
                        .agent_membership(user, &one.agent_id)
                        .await
                        .is_ok_and(|membership| membership.is_some()),
                    None => false,
                };
            if yours {
                own.push((one.agent_id, true));
            } else if one.findable && !text.is_empty() {
                others.push((one.agent_id, false));
            }
        }
        let mut found = Vec::new();
        for (agent, yours) in own.into_iter().chain(others) {
            if self.may_connect(&agent, person).await? {
                let mut face = self.face(&agent).await?;
                face["yours"] = json!(yours);
                found.push(face);
                if found.len() == SHOWN {
                    break;
                }
            }
        }
        Ok(found)
    }

    async fn may_connect(&self, agent: &str, person: Option<&str>) -> Result<bool> {
        for way in Address::Common.ways() {
            let open = match person {
                Some(user) => self.stands(user, agent, *way).await?.is_some(),
                None => self.place(agent, *way).await?.is_some(),
            };
            if open {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// Count one look-up by the address it comes from; the refusal when there were too many.
async fn too_many(
    app: &App,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: &HeaderMap,
) -> Result<Option<Response>, ApiError> {
    let (client, _) = throttle_source(app, peer, headers)?;
    let key = format!("agent-search:{}", webagent_accounts::client_group(client));
    let now = webagent_host_core::now();
    if app
        .login_attempts
        .hit(key.clone(), PER_MINUTE, 60, now)
        .await
    {
        return Ok(None);
    }
    let wait = app.login_attempts.retry_after(&key, PER_MINUTE, now).await;
    let text = "Too many searches. Wait a moment and try again.";
    let mut response = refused(StatusCode::TOO_MANY_REQUESTS, text);
    let headers = response.headers_mut();
    headers.insert(header::RETRY_AFTER, wait.max(1).into());
    Ok(Some(response))
}

pub(crate) async fn agents(
    State(app): State<App>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(sent): Json<Search>,
) -> Result<Response, ApiError> {
    if !own_page(&app, &headers) {
        return Ok(refused(StatusCode::FORBIDDEN, "Invalid request origin"));
    }
    if let Some(refusal) = too_many(&app, peer, &headers).await? {
        return Ok(refusal);
    }
    let door = Door::live(&app);
    if door.open()?.is_none() {
        return Ok(not_found());
    }
    let person = signed_in(&app, &headers).await?;
    let found = door.find(&sent.search, person.as_deref()).await;
    Ok(found.map_or_else(
        |error| failed(&error),
        |agents| uncached(Json(json!({"agents": agents})).into_response()),
    ))
}

/// The agent id behind the short name of a shared chat link. Somebody who is not signed in gets
/// it only for an agent that takes visitors by its link; whether a person may use the agent, the
/// chat itself decides.
pub(crate) async fn agent_of_link(
    State(app): State<App>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Result<Response, ApiError> {
    if let Some(refusal) = too_many(&app, peer, &headers).await? {
        return Ok(refusal);
    }
    let Some(agent) = agent_short_names::agent_of(&app.store.app_pool, &name).await? else {
        return Ok(not_found());
    };
    if signed_in(&app, &headers).await?.is_none()
        && Door::live(&app).guests(&agent).await?.is_none()
    {
        return Ok(not_found());
    }
    Ok(uncached(Json(json!({"id": agent})).into_response()))
}
