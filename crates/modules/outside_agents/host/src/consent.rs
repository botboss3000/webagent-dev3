//! What the consent page shows and what its Allow does (docs/outside-agents.md). What was
//! shown travels sealed through the page, so the person allows exactly what they read and
//! nothing has to be stored for a page somebody only looked at.
use crate::routes::{failed, not_found, uncached, Door};
use crate::standing::{rights, Rights};
use crate::tokens::{issue_code, CONNECTION_SECONDS};
use crate::visitor::cookie;
use crate::{client, Unknown};
use anyhow::Result;
use axum::extract::Extension;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::Json;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use webagent_access::capabilities::CapabilityLevel;
use webagent_access::Role;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_accounts_host::AccountsStore;
use webagent_app_state::{person_only, App, State};
use webagent_host_core::ApiError;
use webagent_outside_agents::{answer_address, Address, Approved, Asked, Basis, Unreadable, Way};
use webagent_storage_host::agent_short_names;
use webagent_store_host::store::StoreExt;

const SEAL: &[u8] = b"outside-consent:v1";
/// How long a shown request may be allowed, in seconds.
const SHOWN_SECONDS: i64 = 10 * 60;
/// The same sentence for an unknown agent, so the page does not tell which agents exist.
pub(crate) const NO_WAY_IN: &str =
    "Your access to this agent does not include outside agents through this \
     way. Ask the agent's owner to switch it on.";
pub(crate) const TOO_OLD: &str = "This request is too old. Reload this page.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Query {
    /// The raw query of the page's own address.
    pub query: String,
    /// The short name of the agent the person chose; for the common address only.
    #[serde(default)]
    pub agent: Option<String>,
    /// How the app uses the agent, where both ways over MCP are open to the person.
    #[serde(default)]
    pub way: Option<Way>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Allowed {
    request: String,
}

/// What was shown, and until when it may be allowed.
#[derive(Serialize, Deserialize)]
pub(crate) struct Shown {
    /// Without a user when it was shown to nobody signed in: only a visitor continues it.
    pub approved: Approved,
    pub state: Option<String>,
    until: i64,
}

pub(crate) fn refused(status: StatusCode, text: &str) -> Response {
    uncached((status, Json(json!({"error": text}))).into_response())
}

/// The words for a request that leads nowhere: the page shows them and sends nobody back.
fn unreadable(what: Unreadable) -> Response {
    let text = match what {
        Unreadable::Query => "This request is not complete, or too long.",
        Unreadable::Client => "This request does not say which app is asking.",
        Unreadable::ReturnAddress => {
            "This app wants you to return to an address it did not register."
        }
        Unreadable::Resource => "This address does not belong to an agent here.",
    };
    refused(StatusCode::BAD_REQUEST, text)
}

/// The person with an account who is signed in in this browser. A guest counts as signed out:
/// a visitor connects by a step of its own.
pub(crate) async fn signed_in(app: &App, headers: &HeaderMap) -> Result<Option<String>> {
    let token = webagent_accounts::session_token(headers);
    let found = app
        .store
        .accounts_repository()
        .inspect_session(token, webagent_host_core::now())
        .await?;
    let Some(found) = found else {
        return Ok(None);
    };
    let principal = webagent_access::Principal::from_account(found.account_state())?;
    let person = principal.active() && principal.role != Role::Guest;
    Ok(found.finish().filter(|_| person).map(|_| principal.user_id))
}

impl Door<'_> {
    /// What the page shows for what it `sent` to `person`, the signed-in
    /// account if there is one. `earlier` is the cookie of a browser that was a visitor before.
    pub async fn preview(
        &self,
        sent: &Query,
        person: Option<&str>,
        earlier: Option<&str>,
    ) -> Result<Response> {
        let Some((settings, origin)) = self.open()? else {
            return Ok(not_found());
        };
        let asked = match Asked::read(&sent.query, origin) {
            Ok(asked) => asked,
            Err(what) => return Ok(unreadable(what)),
        };
        let setups = settings.setups_per_minute;
        let found = client(
            self.store,
            self.attempts,
            setups,
            origin,
            &asked.client_id,
            self.now,
        );
        let app = match found.await {
            Ok(app) => app,
            Err(Unknown::Id) => return Ok(unreadable(Unreadable::Client)),
            Err(Unknown::Document) => {
                let text = "The app that is asking could not be checked. Try again from the app.";
                return Ok(refused(StatusCode::BAD_REQUEST, text));
            }
            Err(Unknown::Busy(wait)) => {
                let text = "Too many apps are connecting at the moment. Try again in a minute.";
                let mut response = refused(StatusCode::TOO_MANY_REQUESTS, text);
                let headers = response.headers_mut();
                headers.insert(header::RETRY_AFTER, wait.into());
                return Ok(response);
            }
        };
        let Some(facts) = app.facts(&asked.redirect_uri) else {
            return Ok(unreadable(Unreadable::ReturnAddress));
        };
        // From here on the way back is the app's own, so it may be answered there.
        let back = |code| {
            let state = asked.state.as_deref();
            answer_address(&asked.redirect_uri, ("error", code), state, origin)
        };
        let code_challenge = match &asked.code_challenge {
            Ok(challenge) => challenge.clone(),
            Err(fault) => {
                let text = "The app that is asking sent a request this site cannot use.";
                let body = json!({"error": text, "deny_url": back(fault.code())});
                return Ok(uncached(
                    (StatusCode::BAD_REQUEST, Json(body)).into_response(),
                ));
            }
        };
        let mut shown = json!({
            "client": {
                "name": facts.name,
                "host": facts.host,
                "return_host": facts.return_host,
                "loopback": asked.redirect_uri.starts_with("http://"),
                "checked": facts.checked,
            },
            "common": asked.address == Address::Common,
            "deny_url": back("access_denied"),
        });
        let Some(name) = asked.address.name().or(sent.agent.as_deref()) else {
            shown["state"] = json!("choose");
            if let Some(user) = person {
                let account = self.store.account_by_id(user).await?.unwrap_or_default();
                shown["account"] = json!({"username": account["username"]});
            }
            return Ok(uncached(Json(shown).into_response()));
        };
        let agent = agent_short_names::agent_of(&self.store.app_pool, name).await?;
        let mut ways = asked.address.ways().to_vec();
        // The one asked for, while it is open; otherwise the first that is.
        ways.sort_by_key(|way| Some(*way) != sent.way);
        let (agent, way, user, basis) = if let Some(user) = person {
            let mut open = Vec::new();
            for way in ways {
                if let Some(agent) = &agent {
                    if let Some(standing) = self.stands(user, agent, way).await? {
                        open.push((way, standing));
                    }
                }
            }
            shown["ways"] = open.iter().map(|(way, _)| json!(way)).collect();
            let (Some(agent), Some((way, standing))) = (agent, open.into_iter().next()) else {
                return Ok(refused(StatusCode::FORBIDDEN, NO_WAY_IN));
            };
            shown["state"] = json!("ready");
            shown["agent"] = self.face(&agent).await?;
            shown["account"] = json!({"username": standing.username});
            shown["level"] = json!(standing.level);
            shown["administrator"] = json!(standing.administrator);
            shown["guard_on"] = json!(standing.guard_on);
            (agent, way, user, standing.basis)
        } else {
            shown["state"] = json!("sign_in");
            // Nothing says that this agent exists unless anybody may reach it.
            let mut open = Vec::new();
            for way in ways {
                if let Some(agent) = &agent {
                    if let Some(place) = self.place(agent, way).await? {
                        open.push((way, place));
                    }
                }
            }
            shown["ways"] = open.iter().map(|(way, _)| json!(way)).collect();
            let (Some(agent), Some((way, place))) = (agent, open.into_iter().next()) else {
                return Ok(uncached(Json(shown).into_response()));
            };
            shown["visitor"] = json!(true);
            shown["agent"] = self.face(&agent).await?;
            shown["guard_on"] = json!(place.guard_on);
            // The guest and its standing come with the press.
            let basis = Basis {
                generation: String::new(),
                level: String::new(),
                administrator: false,
            };
            (agent, way, "", basis)
        };
        shown["way"] = json!(way);
        let time = self.time();
        let sealed = Shown {
            approved: Approved {
                user_id: user.to_owned(),
                agent_id: agent,
                way,
                client: facts,
                basis,
                redirect_uri: asked.redirect_uri,
                code_challenge,
                resource: asked.resource,
                visitor_proof: None,
            },
            state: asked.state,
            until: time + SHOWN_SECONDS,
        };
        if let (None, Some(secret)) = (person, earlier) {
            let visits = self.earlier(secret, &sealed.approved).await?;
            let visits: Vec<Value> = visits
                .iter()
                .map(|visit| json!({"line": visit.line, "last_used_at": visit.last_used_at}))
                .collect();
            shown["earlier_visitors"] = json!(visits);
        }
        let sealed = self
            .store
            .codec
            .seal_bytes(SEAL, &serde_json::to_vec(&sealed)?)?;
        shown["request"] = json!(URL_SAFE_NO_PAD.encode(sealed));
        shown["ends_at"] = json!(time + CONNECTION_SECONDS);
        Ok(uncached(Json(shown).into_response()))
    }

    /// Allow what `request` holds, for the person signed in as `person` by `sign_in`: a
    /// one-time code for the app. Everything is checked again, because the page may have been
    /// open for a while.
    pub async fn approve(&self, request: &str, person: &str, sign_in: &str) -> Result<Response> {
        let Some((_, origin)) = self.open()? else {
            return Ok(not_found());
        };
        let Some(shown) = self.opened(request) else {
            return Ok(refused(StatusCode::GONE, TOO_OLD));
        };
        let approved = shown.approved;
        if approved.user_id != person {
            let text = "You are signed in as someone else now. Reload this page.";
            return Ok(refused(StatusCode::CONFLICT, text));
        }
        let (agent, way) = (&approved.agent_id, approved.way);
        let Some(standing) = self.stands(person, agent, way).await? else {
            return Ok(refused(StatusCode::FORBIDDEN, NO_WAY_IN));
        };
        if standing.basis != approved.basis {
            let text = "Your access to this agent has changed. Reload this page.";
            return Ok(refused(StatusCode::CONFLICT, text));
        }
        if let Some(refusal) = self.confirm_first(&standing, person, sign_in).await? {
            return Ok(refusal);
        }
        let code = issue_code(self.store, &approved, self.time()).await?;
        let state = shown.state.as_deref();
        let redirect = answer_address(&approved.redirect_uri, ("code", &code), state, origin);
        Ok(uncached(
            Json(json!({"redirect": redirect})).into_response(),
        ))
    }

    /// The refusal for an administrator who did not show lately that it is them.
    pub(crate) async fn confirm_first(
        &self,
        standing: &Stands,
        person: &str,
        sign_in: &str,
    ) -> Result<Option<Response>> {
        let accounts = self.store.accounts_repository();
        if !standing.administrator
            || accounts
                .confirmed_recently(person, sign_in, self.now)
                .await?
        {
            return Ok(None);
        }
        let body = json!({"error": "Confirm it is you first", "reauth": true});
        Ok(Some(uncached(
            (StatusCode::FORBIDDEN, Json(body)).into_response(),
        )))
    }

    /// What a page was shown, while it may still be allowed.
    pub(crate) fn opened(&self, request: &str) -> Option<Shown> {
        let sealed = URL_SAFE_NO_PAD.decode(request).ok()?;
        let plain = self.store.codec.unseal_bytes(SEAL, &sealed).ok()?;
        let shown: Shown = serde_json::from_slice(&plain).ok()?;
        (self.time() < shown.until).then_some(shown)
    }

    /// How `user` stands with `agent` now; none when this way is not open to them.
    pub(crate) async fn stands(&self, user: &str, agent: &str, way: Way) -> Result<Option<Stands>> {
        let Some(account) = self.store.account_by_id(user).await? else {
            return Ok(None);
        };
        let live = match self.store.live_access(user, agent).await {
            Ok(live) => live,
            Err(error) => {
                return match error.downcast_ref::<sqlx::Error>() {
                    // No such agent.
                    None | Some(sqlx::Error::RowNotFound) => Ok(None),
                    Some(_) => Err(error),
                };
            }
        };
        let administrator = live.principal.administrator();
        let basis = Basis {
            generation: account["generation"].as_str().unwrap_or_default().into(),
            level: live.capability_level.id.clone(),
            administrator,
        };
        match rights(self.store, user, agent, way, &basis).await? {
            Rights::Open => {}
            Rights::Paused(_) | Rights::Lost(_) => return Ok(None),
        }
        let guard_on = self.guard_on(agent, &live.capability_level).await?;
        Ok(Some(Stands {
            username: account["username"].as_str().unwrap_or_default().into(),
            level: live.capability_level.name,
            administrator,
            guard_on,
            basis,
        }))
    }

    /// What the page shows of `agent` to somebody who may use it.
    pub(crate) async fn face(&self, agent: &str) -> Result<Value> {
        let view = self.store.for_agent(agent).await?;
        let (name, description, color, image): (String, String, String, String) = sqlx::query_as(
            "SELECT name,description,avatar_color,avatar_image FROM agents WHERE id=?",
        )
        .bind(agent)
        .fetch_one(&view.agent_pool)
        .await?;
        let short_name = self.short_name(agent).await?;
        Ok(
            json!({"name":name,"short_name":short_name,"description":description,
            "avatar_color":color,"avatar_image":image}),
        )
    }

    /// Whether the Tool guard of `agent` holds critical tools at `level`.
    pub(crate) async fn guard_on(&self, agent: &str, level: &CapabilityLevel) -> Result<bool> {
        let view = self.store.for_agent(agent).await?;
        let abilities = view.agent_abilities_for(agent).await?;
        // The two places that turn the Tool guard off or make it only record (Engine
        // `guard_mode`): the agent's own setting and the level's.
        let setting = abilities["settings"]["task_progress"]["critical_guard"].as_str();
        Ok(level.runtime.critical_guard_on() && !matches!(setting, Some("off" | "record")))
    }
}

pub(crate) struct Stands {
    username: String,
    level: String,
    administrator: bool,
    guard_on: bool,
    pub basis: Basis,
}

/// The page itself is the same for everyone; it asks for its contents.
pub(crate) async fn page(State(app): State<App>) -> Response {
    match Door::live(&app).open() {
        Ok(Some(_)) => {}
        Ok(None) => return not_found(),
        Err(error) => return failed(&error),
    }
    match webagent_webapp::pages::web_page("connect/connect.html").await {
        Ok(html) => uncached(Html(html).into_response()),
        Err(error) => failed(&error.into()),
    }
}

pub(crate) async fn preview(
    State(app): State<App>,
    headers: HeaderMap,
    Json(sent): Json<Query>,
) -> Response {
    let text = |name| headers.get(name).and_then(|value| value.to_str().ok());
    let host = text(header::HOST).unwrap_or_default();
    if !webagent_accounts::valid_origin(text(header::ORIGIN), host, app.secure) {
        return refused(StatusCode::FORBIDDEN, "Invalid request origin");
    }
    let person = match signed_in(&app, &headers).await {
        Ok(person) => person,
        Err(error) => return failed(&error),
    };
    let door = Door::live(&app);
    let shown = door.preview(&sent, person.as_deref(), cookie(&headers));
    shown.await.unwrap_or_else(|error| failed(&error))
}

/// Refuses everything but a person's own browser sign-in. A guest is a visitor to outside agents:
/// it connects by a step of its own and has no list.
pub(crate) fn own_sign_in(identity: &Value) -> Result<(), ApiError> {
    person_only(identity)?;
    if identity["_credential"] != webagent_access::identity::CredentialKind::Person.name()
        || identity["_role"] == "guest"
    {
        let error = "Sign in with your account to use outside agents";
        return Err(ApiError(StatusCode::FORBIDDEN, error.into()));
    }
    Ok(())
}

/// Behind the ordinary sign-in, with its request token and origin check.
pub(crate) async fn approve(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(sent): Json<Allowed>,
) -> Result<Response, ApiError> {
    own_sign_in(&identity)?;
    let text = |name: &str| identity[name].as_str().unwrap_or_default();
    let door = Door::live(&app);
    Ok(door
        .approve(&sent.request, text("_user_id"), text("_auth_key"))
        .await?)
}
