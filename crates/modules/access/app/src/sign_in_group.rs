//! Which group of accounts somebody means who signs in, signs up or asks for a reset link: that of
//! the agent the page names, or the app's own when it names none.
use crate::{
    access, json, now, ApiError, App, HeaderMap, Response, Result, StatusCode, StoreRootExt, Value,
};
use std::net::IpAddr;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_accounts::groups::{named_group, AccountsId};
use webagent_accounts::{Admission, RequestLimits};
use webagent_accounts_host::group_accounts::GroupAccounts;
use webagent_storage_host::agent_short_names;

/// Where a request of somebody not signed in is answered.
pub struct Asked<'a> {
    pub accounts: GroupAccounts<'a>,
    /// What the handler gets to read.
    pub body: Value,
}

/// The agent a page means by `agent`, its ID or its short name, and the group of its accounts.
/// A page of somebody not signed in often has only the name: who is not let in by the agent is not
/// told that it exists. `None`: there is no such agent, which is answered as if none was named, so
/// that it reads like an agent with the app's accounts.
pub(crate) async fn named_agent(app: &App, agent: &str) -> Result<Option<(String, AccountsId)>> {
    if !access::valid_agent_id(agent) {
        return Ok(None);
    }
    if let Some(group) = app.store.accounts_id_of_agent(agent).await? {
        return Ok(Some((agent.to_owned(), group)));
    }
    let Some(id) = agent_short_names::agent_of(&app.store.app_pool, agent).await? else {
        return Ok(None);
    };
    let group = app.store.accounts_id_of_agent(&id).await?;
    Ok(group.map(|group| (id, group)))
}

/// Somebody not signed in, as far as the limit per address needs it. The limit is counted where the
/// try is answered; this only looks, so that an address over it has no client's file opened.
#[derive(Clone, Copy)]
pub struct Try {
    pub kind: Admission,
    pub client: IpAddr,
}
impl Try {
    async fn may_open(self, app: &App, group: &AccountsId) -> std::result::Result<(), ApiError> {
        if group.is_app() {
            return Ok(());
        }
        let limits = RequestLimits::from_policy(&app.store.read_access_policy()?)?;
        let attempts = &app.login_attempts;
        if attempts.room(&limits, self.kind, self.client, now()).await {
            return Ok(());
        }
        if matches!(self.kind, Admission::Login | Admission::Passkey) {
            webagent_notifications_host_storage::alert(&app.store.app_pool, "login_blocked");
        }
        Err(ApiError(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many tries. Try again in one minute".into(),
        ))
    }
    /// The accounts of `group`, for an agent's page.
    pub async fn open<'a>(
        self,
        app: &'a App,
        group: AccountsId,
    ) -> std::result::Result<GroupAccounts<'a>, ApiError> {
        self.may_open(app, &group).await?;
        Ok(GroupAccounts::open(&app.store, group).await?)
    }
    /// The accounts a one-time value names: a mailed link or a second sign-in step.
    pub async fn of_value<'a>(
        self,
        app: &'a App,
        value: &Value,
    ) -> std::result::Result<GroupAccounts<'a>, ApiError> {
        let value = value.as_str().unwrap_or_default();
        if let Some((group, _)) = named_group(value) {
            self.may_open(app, &group).await?;
        }
        Ok(GroupAccounts::of_value(&app.store, value).await?)
    }
}

impl<'a> Asked<'a> {
    /// Reads `agent` from `body`. A group is only ever found through an agent: a page that names
    /// one itself is refused.
    pub async fn read(
        app: &'a App,
        mut body: Value,
        who: Try,
    ) -> std::result::Result<Asked<'a>, ApiError> {
        if !body["accounts_id"].is_null() {
            return Err(ApiError(
                StatusCode::BAD_REQUEST,
                "accounts_id is not accepted; name the agent".into(),
            ));
        }
        let agent = match &body["agent"] {
            Value::Null => {
                let accounts = GroupAccounts::App(&app.store);
                return Ok(Self { accounts, body });
            }
            Value::String(agent) if agent.len() <= 128 => agent.clone(),
            _ => return Err(ApiError(StatusCode::BAD_REQUEST, "Invalid agent".into())),
        };
        if let Some((agent, group)) = named_agent(app, &agent).await? {
            body["agent"] = json!(agent);
            let accounts = who.open(app, group).await?;
            return Ok(Self { accounts, body });
        }
        body["agent"] = Value::Null;
        Ok(Self {
            accounts: GroupAccounts::App(&app.store),
            body,
        })
    }
}

/// Whether this browser is signed in, as a person or a guest, in another group than `accounts`.
/// Also when that group cannot be looked at: the page then asks before leaving it.
pub async fn signed_in_elsewhere(
    app: &App,
    accounts: &GroupAccounts<'_>,
    headers: &HeaderMap,
) -> std::result::Result<bool, ApiError> {
    let token = webagent_accounts::session_token(headers);
    if webagent_accounts::groups::cookie_group(token).is_none_or(|group| group == accounts.id()) {
        return Ok(false);
    }
    let found = async {
        let old = GroupAccounts::of_cookie(&app.store, token).await?;
        let found = old.repository().inspect_session(token, now()).await?;
        anyhow::Ok(found.is_some())
    };
    Ok(found.await.unwrap_or_else(|error| {
        tracing::warn!(%error, "The sign-in this browser has in another group could not be read");
        true
    }))
}

/// Whether `answer` signs this browser in. Asked before waiting for anything: an answer cannot be
/// borrowed across a wait in a handler.
pub fn signs_in(answer: &Response) -> bool {
    answer.status().is_success() && answer.headers().contains_key("set-cookie")
}

/// The sign-in `answer` gives this browser; `None` when it gives none. Read before waiting for
/// anything, as [`signs_in`].
pub fn new_sign_in(answer: &Response) -> Option<String> {
    if !answer.status().is_success() {
        return None;
    }
    let cookies = answer.headers().get_all("set-cookie").iter();
    let mut cookies = cookies.filter_map(|cookie| cookie.to_str().ok());
    let token = cookies.find_map(|cookie| cookie.strip_prefix("v3_session="))?;
    Some(token.split(';').next().unwrap_or_default().to_owned())
}

/// Puts a person of a client who signed in with `token` at the agent named in `body` on its People
/// list, as the first chat would: its owner can look up by name only people of the app, so until
/// then could neither see nor block them. Gives no access, and leaves an entry that is there, a
/// block too, as it is. A failure ends no sign-in; the first chat tries again.
pub async fn list_at_agent(app: &App, accounts: &GroupAccounts<'_>, body: &Value, token: &str) {
    let Some(agent) = body["agent"].as_str().filter(|_| !accounts.id().is_app()) else {
        return;
    };
    let listed = async {
        let repository = accounts.repository();
        let found = repository.inspect_session(token, now()).await?;
        if let Some(user) = found
            .as_ref()
            .and_then(|one| one.account_state()["user_id"].as_str())
        {
            app.store.record_agent_visit(user, agent).await?;
        }
        anyhow::Ok(())
    };
    if let Err(error) = listed.await {
        tracing::warn!(%error, agent, "Somebody who signed in is not on the agent's People list yet");
    }
}

/// After a sign-in in `accounts` worked: ends the one this browser had in another group, since its
/// cookie is replaced. Within a group everything stays as it was. Its notification devices are the
/// app's, so they end also when the group cannot be opened.
pub async fn leave_other_group(app: &App, accounts: &GroupAccounts<'_>, headers: &HeaderMap) {
    let token = webagent_accounts::session_token(headers);
    if webagent_accounts::groups::cookie_group(token).is_none_or(|old| old == accounts.id()) {
        return;
    }
    let app_accounts = GroupAccounts::App(&app.store);
    app_accounts.repository().end_devices_of(token).await;
    let ended = async {
        let old = GroupAccounts::of_cookie(&app.store, token).await?;
        old.repository().logout(token).await
    };
    if let Err(error) = ended.await {
        tracing::warn!(%error, "The sign-in this browser had before could not be ended");
    }
}
