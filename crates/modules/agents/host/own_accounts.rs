//! "Give this agent its own accounts": what the owner reads first, and the change itself
//! (docs/account-databases.md, "Groups for clients").
use super::{denied, may_own_agents, principal, super_bridge};
use crate::{Api, ApiError, App, State};
use axum::{extract::Path, http::StatusCode, Extension, Json};
use serde_json::{json, Value};
use std::future::Future;
use webagent_access::{Principal, Role};
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore};
use webagent_accounts::group_making as groups;
use webagent_accounts::groups::ClientAccounts;
use webagent_accounts_host::groups::{AccountsId, ClientGroup};
use webagent_accounts_host::{AccountsStore, ListedAccount};
use webagent_agents::own_accounts::AgentAccounts;
use webagent_agents::repository::Repository;

const CHANGED: &str = "Agent changed; reload and try again";

// The steps of a change return `impl Future + Send`: the compiler cannot work out by itself that
// these borrowing futures may run in a task of their own (rust-lang/rust#100013).

/// The agent's owner or an administrator; never an Operator, whom the owner only lets help.
fn may_change<'a>(
    app: &'a App,
    identity: &'a Value,
    agent: &'a str,
) -> impl Future<Output = Result<String, ApiError>> + Send + 'a {
    webagent_boundary::future(may_change_now(app, identity, agent))
}
async fn may_change_now(app: &App, identity: &Value, agent: &str) -> Result<String, ApiError> {
    let caller = principal(app, identity).await?;
    // Also for an administrator who has no place in the agent.
    let rights = app
        .store
        .agent_authority(&caller.user_id, agent)
        .await
        .map_err(|_| denied())?;
    let owner = rights["owner_id"].as_str().ok_or_else(denied)?.to_owned();
    let allowed = owner == caller.user_id || caller.administrator();
    if !allowed || rights["blocked"] == true || !may_own_agents(app, &caller).await? {
        return Err(denied());
    }
    if webagent_agents::built_in::is(agent) {
        return Err(crate::bad("A built-in agent keeps the app's own accounts"));
    }
    Ok(owner)
}

fn accounts_of<'a>(
    app: &'a App,
    agent: &'a str,
) -> impl Future<Output = anyhow::Result<AgentAccounts>> + Send + 'a {
    webagent_boundary::future(read_accounts(app, agent))
}
async fn read_accounts(app: &App, agent: &str) -> anyhow::Result<AgentAccounts> {
    let view = app.store.for_agent(agent).await?;
    let port = super_bridge::AgentsPort(&app.store);
    let agent = Repository::new(&view.agent_pool, agent, &port)?;
    agent.accounts().await
}

fn settings(app: &App) -> anyhow::Result<ClientAccounts> {
    ClientAccounts::from_policy(&app.store.read_access_policy()?)
}
/// New groups may be made and linked. Switching it off leaves every group in use as it is.
fn switched_on(app: &App) -> anyhow::Result<bool> {
    Ok(settings(app)?.enabled)
}

/// Who of the agent's people keeps it with accounts of its own, by the rule that decides it
/// afterwards, and how many do not.
async fn people(app: &App, agent: &str, owner: &str, to: &AccountsId) -> anyhow::Result<Value> {
    let (mut stay, mut leave, mut guests, mut unreadable) = (Vec::new(), 0_u64, 0_u64, 0_u64);
    for member in app.store.agent_memberships(agent).await? {
        let user = member["user_id"].as_str().unwrap_or_default();
        if member["relationship"] == "revoked" || member["origin"] == "removed" {
            continue;
        }
        let account = match app.store.listed_account(user).await? {
            ListedAccount::Gone => continue,
            ListedAccount::Unreadable => {
                unreadable += 1;
                continue;
            }
            ListedAccount::Whole(account) => account,
        };
        let person = Principal::from_account(&account)?;
        if webagent_access::client_accounts::app_account_stays(to, user == owner, &person, &member)?
        {
            stay.push(json!({"username":account["username"],"operator":member["agent_operator"]}));
        } else if person.role == Role::Guest {
            guests += 1;
        } else {
            leave += 1;
        }
    }
    Ok(json!({"stay":stay,"people":leave,"guests":guests,"unreadable":unreadable}))
}

pub(crate) async fn read(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    let owner = may_change(&app, &identity, &id).await?;
    // Before the counts, so a change of the agent meanwhile makes the button's revision an old one.
    let now = accounts_of(&app, &id).await?;
    let used = AccountsId::parse(&now.accounts_id)?;
    let body = if used.is_app() {
        let on = switched_on(&app)?;
        let mut body = json!({"accounts":"app","can_change":on});
        if on {
            // Reads the account of every member, so only when somebody can use the answer.
            let own = groups::id_for(&owner, &id)?;
            body["who"] = people(&app, &id, &owner, &own).await?;
        }
        body
    } else {
        json!({"accounts":"own","can_change":groups::is_empty(&app.store.app_pool, &used).await?})
    };
    let mut body = body;
    body["revision"] = json!(now.revision);
    Ok(Json(body))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AccountsChange {
    /// The one [`read`] answered with the counts the owner saw.
    expected_revision: u64,
    /// `own`, `app_accounts`, or the ID of another group of the same owner.
    accounts: String,
}

pub(crate) async fn change(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<AccountsChange>,
) -> Api {
    // Runs to its end when the browser or a proxy gives up waiting, so no work goes on.
    webagent_boundary::spawn(change_now(app, identity, id, body))
        .await
        .map_err(|error| ApiError::from(anyhow::Error::from(error)))?
}

async fn change_now(app: App, identity: Value, id: String, body: AccountsChange) -> Api {
    let (app, identity, id) = (&app, &identity, id.as_str());
    let owner = may_change(app, identity, id).await?;
    let before = accounts_of(app, id).await?;
    if before.revision != body.expected_revision {
        return Err(crate::conflict(CHANGED));
    }
    let to = match body.accounts.as_str() {
        "own" => groups::id_for(&owner, id)?,
        other => AccountsId::parse(other).map_err(|_| crate::bad("Unknown accounts"))?,
    };
    if to.as_str() == before.accounts_id {
        return Err(crate::conflict("The agent uses these accounts already"));
    }
    if !to.is_app() {
        if !switched_on(app)? {
            return Err(denied());
        }
        if body.accounts == "own" {
            // Before the gate: making a file takes time, and nobody uses it yet.
            let most = settings(app)?.groups_per_owner;
            webagent_accounts_host::group_making::make(&app.store, &owner, id, most)
                .await
                .map_err(|error| match error.downcast::<groups::TooManyGroups>() {
                    Ok(full) => crate::conflict(&full.to_string()),
                    Err(error) => error.into(),
                })?;
        }
    }
    // Opened before the gate, which everybody waits for, and kept open until the change is made.
    // Finished and readable, or nobody could sign in to the agent afterwards.
    let _open = if to.is_app() {
        None
    } else {
        Some(open(app, &owner, &to).await?)
    };
    let after = {
        let _guard = app.gate.lock().await;
        // All of it again: the rights, the setting and the agent may have changed meanwhile.
        if may_change(app, identity, id).await? != owner {
            return Err(denied());
        }
        link(app, id, &owner, &before, &to).await?
    };
    let mut answer =
        json!({"accounts":if to.is_app() {"app"} else {"own"},"revision":after.revision});
    // The change is saved and decides every access from now on. Work in progress stops at its next
    // step by itself; this ends it at once. A failure is reported, never as a failed change.
    let cause = "this agent uses other accounts now";
    if let Err(error) = stop_work(app, id, cause).await {
        answer["follow_up_error"] = json!(error.1);
    }
    Ok(Json(answer))
}

const OCCUPIED: &str =
    "Somebody already has an account with this agent, so it keeps its own accounts";

fn stop_work<'a>(
    app: &'a App,
    agent: &'a str,
    cause: &'a str,
) -> impl Future<Output = Result<(), ApiError>> + Send + 'a {
    webagent_boundary::future(webagent_app_runs::stop_agent_runs(app, agent, cause))
}

/// Checks and makes the change from `before` to `to`. Called under the gate.
fn link<'a>(
    app: &'a App,
    id: &'a str,
    owner: &'a str,
    before: &'a AgentAccounts,
    to: &'a AccountsId,
) -> impl Future<Output = Result<AgentAccounts, ApiError>> + Send + 'a {
    webagent_boundary::future(link_now(app, id, owner, before, to))
}
async fn link_now(
    app: &App,
    id: &str,
    owner: &str,
    before: &AgentAccounts,
    to: &AccountsId,
) -> Result<AgentAccounts, ApiError> {
    allowed(app, owner, before, to).await?;
    let view = app.store.for_agent(id).await?;
    if crate::agent_storage::deletion_marked(&app.store.root, id) {
        return Err(crate::conflict(webagent_agents::service::DELETION_BEGUN));
    }
    let port = super_bridge::AgentsPort(&app.store);
    let agent = Repository::new(&view.agent_pool, id, &port)?;
    let changed = |error: anyhow::Error| {
        if error.to_string() == "Agent revision changed" {
            crate::conflict(CHANGED)
        } else {
            error.into()
        }
    };
    agent
        .set_accounts(before, to.as_str())
        .await
        .map_err(changed)
}

fn open<'a>(
    app: &'a App,
    owner: &'a str,
    group: &'a AccountsId,
) -> impl Future<Output = Result<ClientGroup<'a>, ApiError>> + Send + 'a {
    webagent_boundary::future(open_now(app, owner, group))
}
async fn open_now<'a>(
    app: &'a App,
    owner: &str,
    group: &AccountsId,
) -> Result<ClientGroup<'a>, ApiError> {
    owned(app, owner, group).await?;
    Ok(webagent_accounts_host::groups::open(&app.store, group.clone()).await?)
}

/// Refuses a group that is not `owner`'s or not in use; the same answer as for none.
async fn owned(app: &App, owner: &str, group: &AccountsId) -> Result<(), ApiError> {
    let row = groups::row(&app.store.app_pool, group).await?;
    if row.is_none_or(|row| row.owner_id != owner || row.state != "in_use") {
        return Err(ApiError(StatusCode::NOT_FOUND, "Unknown accounts".into()));
    }
    Ok(())
}

/// Whether the agent of `owner` may use `to` instead. Called under the gate. A sign-up holds it too
/// and asks again which group the agent uses (`Host::agent_uses`), so nobody slips in between.
async fn allowed(
    app: &App,
    owner: &str,
    before: &AgentAccounts,
    to: &AccountsId,
) -> Result<(), ApiError> {
    let from = AccountsId::parse(&before.accounts_id)?;
    if !from.is_app() && !groups::is_empty(&app.store.app_pool, &from).await? {
        return Err(crate::conflict(OCCUPIED));
    }
    if to.is_app() {
        return Ok(());
    }
    if !switched_on(app)? {
        return Err(denied());
    }
    owned(app, owner, to).await
}
