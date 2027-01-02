//! Connecting without an account (docs/outside-agents/access.md, section 7). One connection is
//! one guest, whatever addresses its calls come from. A cookie of its own lets the same browser
//! find that guest again; the browser is never signed in as it.
use crate::consent::{refused, NO_WAY_IN, TOO_OLD};
use crate::handover::own_page;
use crate::routes::{failed, not_found, uncached, Door};
use crate::store::{digest, end_in};
use crate::tokens::issue_code;
use anyhow::{anyhow, Result};
use axum::extract::{ConnectInfo, Extension};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use rand::RngCore;
use serde::Deserialize;
use serde_json::json;
use std::net::{IpAddr, SocketAddr};
use webagent_access::{Principal, Role};
use webagent_access_host_storage::{AccessRepositoryStore, CapabilityStore};
use webagent_accounts::guest_log::GuestAttempt;
use webagent_accounts::{GuestRefusal, GuestTarget, RegistrationMode, RequestLimits};
use webagent_accounts_host::group_accounts::GroupAccounts;
use webagent_accounts_host::AccountsStore;
use webagent_app_access::account_authentication::throttle_source;
use webagent_app_access::guest_rules::guest_target_of;
use webagent_app_state::{App, State};
use webagent_host_core::ApiError;
use webagent_outside_agents::{answer_address, client_key, Approved, EndReason, Way};
use webagent_storage_host::StorageStore;

/// The return cookie. Only the consent page's own requests carry it.
const COOKIE: &str = "v3_outside";
/// 400 days, the longest lifetime browsers keep.
const COOKIE_SECONDS: u64 = 400 * 86_400;
/// The level every visitor stands on.
const LEVEL: &str = "visitor";
/// Earlier visits the page offers at most, the last used first.
const EARLIER: i64 = 5;
/// A guest stays this long after its last connection ended, so connecting again right after
/// the 30 days still finds it.
const KEPT_AFTER_END: i64 = 7 * 24 * 60 * 60;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pressed {
    request: String,
    /// The earlier visit to continue; none starts as a new visitor.
    line: Option<String>,
}

/// Where the press came from, for the guest creation log.
pub(crate) struct Caller<'a> {
    pub client: IpAddr,
    pub via_edge: bool,
    pub headers: &'a HeaderMap,
}

/// An agent that takes visitors through the asked way now.
pub(crate) struct Place {
    pub guard_on: bool,
    target: GuestTarget,
}

/// A visit this browser made before.
pub(crate) struct Earlier {
    pub line: String,
    pub last_used_at: i64,
    user: String,
}

/// The browser's return cookie, when it has the form this module gives it.
pub(crate) fn cookie(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|one| one.trim().strip_prefix(COOKIE)?.strip_prefix('='))
        .filter(|secret| secret.len() == 64 && secret.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

/// Lets a test change records between the two looks at the owner's account ([`Door::guests`]).
#[cfg(test)]
pub(crate) mod between_looks {
    use std::{cell::RefCell, collections::VecDeque, future::Future, pin::Pin};

    pub(crate) type Change = Pin<Box<dyn Future<Output = ()> + Send>>;
    tokio::task_local! {
        /// One change for each round, in order.
        pub(crate) static CHANGES: RefCell<VecDeque<Change>>;
    }

    pub(super) async fn change() {
        let next = CHANGES
            .try_with(|changes| changes.borrow_mut().pop_front())
            .ok()
            .flatten();
        if let Some(change) = next {
            change.await;
        }
    }
}

/// Whether somebody without an account may connect to `agent` by `way` now. Whether outside
/// agents are on in the whole app is asked elsewhere.
pub async fn visitors_allowed(app: &App, agent: &str, way: Way) -> Result<bool> {
    Ok(Door::live(app).place(agent, way).await?.is_some())
}

impl Door<'_> {
    /// Whether the app takes guests and `agent` takes them through its app link, before any
    /// switch for outside agents is looked at.
    pub(crate) async fn guests(&self, agent: &str) -> Result<Option<GuestTarget>> {
        let policy = self.store.read_access_policy()?;
        // `rights` refuses the Designer agent as well, but only once a guest exists.
        if RegistrationMode::from_policy(&policy)? != RegistrationMode::Open
            || webagent_configuration::designer::is_designer(agent)
        {
            return Ok(None);
        }
        let days = RequestLimits::from_policy(&policy)?.default_guest_retention_days;
        // The owner and their account are read before and after what the agent allows, so an
        // older permission never meets a newer account (`Repository::accounts_unchanged`).
        let access = self.store.access_repository();
        let mut looks = webagent_access::account_looks::Looks::default();
        loop {
            let Some(owner) = self.directory_owner(agent).await? else {
                return Ok(None);
            };
            let stored = access.look_at_accounts(&owner, None, &mut looks).await?;
            let target = guest_target_of(self.store, days, agent, true).await?;
            #[cfg(test)]
            between_looks::change().await;
            if !access
                .accounts_unchanged(&stored, &owner, None, &mut looks)
                .await?
            {
                continue;
            }
            if self.directory_owner(agent).await?.as_deref() != Some(owner.as_str()) {
                anyhow::bail!("Agent owner conflict");
            }
            let blocked = access.stored_owner_block(stored.caller.as_deref())?;
            return Ok(target.filter(|_| blocked.is_none()));
        }
    }

    /// The owner the agent directory names, `None` for an unknown agent.
    async fn directory_owner(&self, agent: &str) -> Result<Option<String>> {
        Ok(
            sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
                .bind(agent)
                .fetch_optional(&self.store.app_pool)
                .await?,
        )
    }

    /// Whether somebody without an account may connect to `agent` this way: its guests are let
    /// in, and its Visitor level has the way on.
    pub(crate) async fn place(&self, agent: &str, way: Way) -> Result<Option<Place>> {
        let Some(target) = self.guests(agent).await? else {
            return Ok(None);
        };
        let level = self
            .store
            .capability_levels(agent)
            .await?
            .effective(LEVEL)?;
        if !way.open_in(&level.outside_access) {
            return Ok(None);
        }
        let guard_on = self.guard_on(agent, &level).await?;
        Ok(Some(Place { guard_on, target }))
    }

    /// The visits the holder of the cookie `secret` made with the same agent, way and app, and
    /// can go back to. All four must match: another browser, app or agent never finds a guest.
    pub(crate) async fn earlier(&self, secret: &str, asked: &Approved) -> Result<Vec<Earlier>> {
        let (agent, way) = (&asked.agent_id, asked.way);
        let rows: Vec<(String, String, i64)> = sqlx::query_as(
            "SELECT line_id,user_id,MAX(COALESCE(last_used_at,created_at)) AS used \
             FROM outside_connections \
             WHERE visitor_proof=? AND agent_id=? AND way=? AND client_key=? \
             GROUP BY line_id,user_id ORDER BY used DESC LIMIT ?",
        )
        .bind(digest(secret))
        .bind(agent)
        .bind(way.as_str())
        .bind(client_key(&asked.client, &asked.redirect_uri))
        .bind(EARLIER)
        .fetch_all(&self.store.app_pool)
        .await?;
        let mut found = Vec::with_capacity(rows.len());
        for (line, user, last_used_at) in rows {
            if self.still_visitor(&user).await? && self.stands(&user, agent, way).await?.is_some() {
                found.push(Earlier {
                    line,
                    last_used_at,
                    user,
                });
            }
        }
        Ok(found)
    }

    /// Whether `user` is still the guest a connection made. One who has registered since is a
    /// person with a sign-in of their own.
    async fn still_visitor(&self, user: &str) -> Result<bool> {
        let Some(account) = self.store.account_by_id(user).await? else {
            return Ok(false);
        };
        Ok(account["outside_visitor"] == true
            && Principal::from_account(&account)?.role == Role::Guest)
    }

    /// Continue what `request` holds as a visitor: the earlier one named by `line`, or a new
    /// guest. Nothing is created unless everything still allows it.
    pub(crate) async fn visitor(
        &self,
        request: &str,
        line: Option<&str>,
        caller: &Caller<'_>,
    ) -> Result<Response> {
        let Some((settings, origin)) = self.open()? else {
            return Ok(not_found());
        };
        let Some(shown) = self.opened(request) else {
            return Ok(refused(StatusCode::GONE, TOO_OLD));
        };
        let mut approved = shown.approved;
        if !approved.user_id.is_empty() {
            let text = "You were signed in when this page opened. Reload this page.";
            return Ok(refused(StatusCode::CONFLICT, text));
        }
        let Some(place) = self.place(&approved.agent_id, approved.way).await? else {
            return Ok(refused(StatusCode::FORBIDDEN, NO_WAY_IN));
        };
        let own = cookie(caller.headers);
        let user = if let Some(line) = line {
            let earlier = match own {
                Some(secret) => self.earlier(secret, &approved).await?,
                None => Vec::new(),
            };
            let Some(visit) = earlier.into_iter().find(|visit| visit.line == line) else {
                let text = "That earlier visit is no longer available. Start as a new visitor.";
                return Ok(refused(StatusCode::CONFLICT, text));
            };
            visit.user
        } else {
            let cap = place
                .target
                .outside_cap(settings.visitors_per_agent_per_day);
            match self.new_guest(cap, &place.target, caller).await? {
                Ok(user) => user,
                Err(refusal) => {
                    let (status, text) = refusal.answer();
                    return Ok(refused(status, text));
                }
            }
        };
        let stands = self.stands(&user, &approved.agent_id, approved.way);
        let Some(standing) = stands.await? else {
            return Ok(refused(StatusCode::FORBIDDEN, NO_WAY_IN));
        };
        let secret = own.map_or_else(new_secret, str::to_owned);
        approved.user_id = user;
        approved.basis = standing.basis;
        approved.visitor_proof = Some(digest(&secret));
        let code = issue_code(self.store, &approved, self.time()).await?;
        let state = shown.state.as_deref();
        let redirect = answer_address(&approved.redirect_uri, ("code", &code), state, origin);
        let mut response = uncached(Json(json!({"redirect": redirect})).into_response());
        if own.is_none() {
            let set = format!(
                "{COOKIE}={secret}; HttpOnly; Secure; SameSite=Strict; \
                 Path=/api/v3/oauth/consent; Max-Age={COOKIE_SECONDS}"
            );
            let headers = response.headers_mut();
            headers.insert(header::SET_COOKIE, HeaderValue::try_from(set)?);
        }
        Ok(response)
    }

    /// A new guest for one connection, admitted under the agent's daily number for outside
    /// agents and no other cap.
    async fn new_guest(
        &self,
        cap: u32,
        target: &GuestTarget,
        caller: &Caller<'_>,
    ) -> Result<std::result::Result<String, GuestRefusal>> {
        let group = match self.store.accounts_id_of_agent(&target.agent).await? {
            Some(group) => GroupAccounts::open(self.store, group).await?,
            None => return Err(anyhow!("The agent of a new guest is gone")),
        };
        let accounts = group.repository();
        let attempt = GuestAttempt {
            client: caller.client,
            via_edge: caller.via_edge,
            browser: webagent_accounts::browser_id(caller.headers),
            via: "outside",
            site: None,
            headers: caller.headers,
        };
        let admitted = accounts.admit_outside_guest(cap, target, &attempt, self.now);
        let entry = match admitted.await? {
            Ok(entry) => entry,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let account = accounts
            .create_outside_guest_account(webagent_access::initial_guest_access())
            .await?;
        let user = account["user_id"]
            .as_str()
            .ok_or_else(|| anyhow!("A new guest has no id"))?;
        accounts.guest_entry_created(entry, user).await?;
        webagent_app_state::guest_created(&self.store.app_pool, user, self.now).await?;
        Ok(Ok(user.to_owned()))
    }
}

fn new_secret() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    webagent_outside_agents::hex(&bytes)
}

/// Nobody is signed in here, so the page's own address on the request is what tells a press on
/// it from another site's.
pub(crate) async fn visitor(
    State(app): State<App>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(sent): Json<Pressed>,
) -> Result<Response, ApiError> {
    if !own_page(&app, &headers) {
        return Ok(refused(StatusCode::FORBIDDEN, "Invalid request origin"));
    }
    let (client, via_edge) = throttle_source(&app, peer, &headers)?;
    let caller = Caller {
        client,
        via_edge,
        headers: &headers,
    };
    let _guard = app.gate.lock().await;
    let door = Door::live(&app);
    let answer = door.visitor(&sent.request, sent.line.as_deref(), &caller);
    Ok(answer.await.unwrap_or_else(|error| failed(&error)))
}

/// Until when the guest `user` has to stay for its connections; none when they hold it no
/// longer. The tables may not exist yet when the guest clean-up asks.
pub async fn kept_until(store: &StorageStore, user: &str, now: u64) -> Result<Option<u64>> {
    crate::schema(&store.app_pool).await?;
    let end: Option<i64> = sqlx::query_scalar(
        "SELECT MAX(COALESCE(ended_at,expires_at)) FROM outside_connections WHERE user_id=?",
    )
    .bind(user)
    .fetch_one(&store.app_pool)
    .await?;
    Ok(end
        .and_then(|end| u64::try_from(end.saturating_add(KEPT_AFTER_END)).ok())
        .filter(|until| *until > now))
}

/// Remove what the connections of a guest that is being removed left: their rows, tokens,
/// links and pages.
pub async fn forget_guest(store: &StorageStore, user: &str, now: u64) -> Result<()> {
    crate::schema(&store.app_pool).await?;
    let now = i64::try_from(now)?;
    let mut tx = store.app_pool.begin_with("BEGIN IMMEDIATE").await?;
    let open: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM outside_connections WHERE user_id=? AND ended_at IS NULL",
    )
    .bind(user)
    .fetch_all(&mut *tx)
    .await?;
    for id in open {
        end_in(store, &mut tx, &id, EndReason::GuestRemoved, now).await?;
    }
    for delete in [
        "DELETE FROM outside_tokens WHERE user_id=?",
        "DELETE FROM handover_links WHERE user_id=?",
        "DELETE FROM handover_pages WHERE user_id=?",
        "DELETE FROM outside_connections WHERE user_id=?",
    ] {
        sqlx::query(delete).bind(user).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}
