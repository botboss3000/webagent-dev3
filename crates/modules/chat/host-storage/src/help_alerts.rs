//! Alerting an agent's staff that somebody in a chat asked for a person: whom to alert, staging
//! the alerts with the request, whether an alert still holds, and the hourly pass over them
//! (docs/shared-conversations.md, docs/push-notifications.md). The rows and jobs belong to
//! `webagent-notifications`; the request is the document in the chat owner's database.
use crate::shared_chat::{settings, SharedChatStore};
use anyhow::Result;
use serde_json::Value;
use sqlx::{Sqlite, Transaction};
use std::collections::BTreeMap;
use std::future::Future;
use webagent_access::{Principal, Role};
use webagent_accounts_host::{AccountsStore, ListedAccount};
use webagent_chat::help::{staff_may_join, HelpRequest, HelpStatus};
use webagent_notifications::help_alerts;
use webagent_notifications::push::{help, jobs};
use webagent_storage_host::StorageStore;

/// Chats the hourly pass reads at a time.
const PASS_CHATS: i64 = 50;
const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;

/// Whether `user` may help in chats of `agent` and be alerted about them now: its owner or an
/// active Operator, never a guest, a test account or a suspended one, and nobody while the agent
/// is stopped. An installation administrator counts only as one of these.
pub fn is_staff<'a>(
    store: &'a StorageStore,
    user: &'a str,
    agent: &'a str,
) -> impl Future<Output = Result<bool>> + Send + 'a {
    webagent_boundary::future(async move {
        let Some(account) = store.account_by_id(user).await? else {
            return Ok(false);
        };
        let person = Principal::from_account(&account)?;
        if !person.active() || person.role == Role::Guest || person.test_account {
            return Ok(false);
        }
        let view = match store.for_agent(agent).await {
            Ok(view) => view,
            Err(error) if webagent_storage_host::agent_stop::is_stopped(&error) => {
                return Ok(false)
            }
            Err(error) => return Err(error),
        };
        let authority = view
            .access_repository()
            .agent_authority(user, agent)
            .await?;
        Ok(authority["can_manage"] == true)
    })
}

/// Whether `user` is staff of any agent. The agents they own are looked at first; for the others
/// one membership row each is read. An agent that cannot be read gives no right.
pub fn is_staff_of_any_agent<'a>(
    store: &'a StorageStore,
    user: &'a str,
) -> impl Future<Output = Result<bool>> + Send + 'a {
    webagent_boundary::future(async move {
        let agents: Vec<(String, bool)> =
            sqlx::query_as("SELECT id,owner_id=? AS own FROM agent_directory ORDER BY own DESC,id")
                .bind(user)
                .fetch_all(&store.app_pool)
                .await?;
        for (agent, own) in agents {
            if (own || appointed(store, user, &agent).await.unwrap_or(false))
                && is_staff(store, user, &agent).await.unwrap_or(false)
            {
                return Ok(true);
            }
        }
        Ok(false)
    })
}

/// Whether `user`'s membership of `agent` names them an Operator.
async fn appointed(store: &StorageStore, user: &str, agent: &str) -> Result<bool> {
    let view = store.for_agent(agent).await?;
    let membership = view
        .access_repository()
        .agent_membership(user, agent)
        .await?;
    Ok(membership.is_some_and(|member| operator(&member)))
}

fn operator(member: &Value) -> bool {
    member["agent_administrator"] == true && member["relationship"] == "member"
}

/// Whom a request in a chat of `agent` alerts: its owner and active Operators, less the asker and
/// the chat's owner. Worked out before the request's transaction. Nobody for a test account's
/// chat, which no ordinary account may join.
pub fn recipients<'a>(
    store: &'a StorageStore,
    agent: &'a str,
    asker: &'a str,
    chat_owner: &'a str,
) -> impl Future<Output = Result<Vec<String>>> + Send + 'a {
    webagent_boundary::future(reachable(store, agent, asker, chat_owner, false))
}

/// Whether a request in a chat of `agent` would alert anybody ([`recipients`], stopping at the
/// first): for a page that only offers the button.
pub fn anybody_to_alert<'a>(
    store: &'a StorageStore,
    agent: &'a str,
    asker: &'a str,
    chat_owner: &'a str,
) -> impl Future<Output = Result<bool>> + Send + 'a {
    webagent_boundary::future(async move {
        Ok(!reachable(store, agent, asker, chat_owner, true)
            .await?
            .is_empty())
    })
}

async fn reachable(
    store: &StorageStore,
    agent: &str,
    asker: &str,
    chat_owner: &str,
    first_only: bool,
) -> Result<Vec<String>> {
    if store
        .accounts_repository()
        .is_test_account_id(chat_owner)
        .await?
    {
        return Ok(Vec::new());
    }
    let owner: Option<String> =
        sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
            .bind(agent)
            .fetch_optional(&store.app_pool)
            .await?;
    let Some(owner) = owner else {
        return Ok(Vec::new());
    };
    // Nobody runs an agent whose owner's account cannot be read.
    if store.listed_account(&owner).await? == ListedAccount::Unreadable {
        return Ok(Vec::new());
    }
    let wanted = |user: &str| user != asker && user != chat_owner;
    let mut found = Vec::new();
    if wanted(&owner) && staff_now(store, &owner, agent).await? {
        found.push(owner.clone());
    }
    if first_only && !found.is_empty() {
        return Ok(found);
    }
    let view = match store.for_agent(agent).await {
        Ok(view) => view,
        Err(error) if webagent_storage_host::agent_stop::is_stopped(&error) => {
            return Ok(Vec::new())
        }
        Err(error) => return Err(error),
    };
    // Every member of the agent, visitors and blocked ones too: only Operators are looked at.
    for member in view.access_repository().agent_memberships(agent).await? {
        let Some(user) = member["user_id"].as_str().filter(|_| operator(&member)) else {
            continue;
        };
        if user != owner && wanted(user) && staff_now(store, user, agent).await? {
            found.push(user.to_owned());
            if first_only {
                break;
            }
        }
    }
    Ok(found)
}

/// [`is_staff`] for a pass over several people: nobody is alerted through an account that cannot be
/// read, and the others still are.
async fn staff_now(store: &StorageStore, user: &str, agent: &str) -> Result<bool> {
    Ok(store.listed_account(user).await?.whole().is_some() && is_staff(store, user, agent).await?)
}

/// The agent's name, for the title of a notification and the list of requests.
pub fn agent_name<'a>(
    store: &'a StorageStore,
    agent: &'a str,
) -> impl Future<Output = Result<String>> + Send + 'a {
    webagent_boundary::future(async move {
        let view = store.for_agent(agent).await?;
        Ok(sqlx::query_scalar("SELECT name FROM agents WHERE id=?")
            .bind(agent)
            .fetch_one(&view.agent_pool)
            .await?)
    })
}

fn seconds(at: u64) -> i64 {
    i64::try_from(at).unwrap_or(i64::MAX)
}

fn alert<'a>(
    session_id: &'a str,
    agent_id: &'a str,
    owner_id: &'a str,
    request_id: &'a str,
    requested_at: u64,
) -> help::Request<'a> {
    let requested_at = seconds(requested_at);
    help::Request {
        session_id,
        agent_id,
        owner_id,
        request_id,
        requested_at,
        expires_at: requested_at
            .saturating_add(i64::from(settings().help_open_days).saturating_mul(DAY)),
    }
}

/// Stage one alert for each of `recipients` ([`recipients`]) about the `pending` request `help`
/// of chat `sid`, inside the transaction of the chat owner's `store` that makes or opens it.
pub async fn stage(
    store: &StorageStore,
    tx: &mut Transaction<'_, Sqlite>,
    sid: &str,
    agent: &str,
    help: &HelpRequest,
    recipients: &[String],
) -> Result<()> {
    let request = alert(sid, agent, &store.user_id, &help.id, help.requested_at);
    store.stage_help_push(tx, &request, recipients).await
}

/// A request that still waits for staff, as the chat owner's database has it now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    pub agent_id: String,
    pub request: HelpRequest,
    /// Staff may join the chat now.
    pub may_join: bool,
    /// Its time ran out; nothing has ended it yet.
    pub ran_out: bool,
}

/// Request `request` of chat `sid` of `owner` when it still waits for staff at `now`. `None`: it
/// was taken or ended, or its chat, its owner or the agent is gone. An error says nothing.
pub fn waiting<'a>(
    store: &'a StorageStore,
    owner: &'a str,
    sid: &'a str,
    request: &'a str,
    now: u64,
) -> impl Future<Output = Result<Option<Waiting>>> + Send + 'a {
    webagent_boundary::future(async move {
        let Some(chat) = store.shared_directory(sid).await? else {
            return Ok(None);
        };
        let Some(agent) = chat["agent_id"]
            .as_str()
            .filter(|_| chat["owner_id"] == owner)
        else {
            return Ok(None);
        };
        let there: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM agent_directory WHERE id=?)")
                .bind(agent)
                .fetch_one(&store.app_pool)
                .await?;
        if !there || !store.account_exists(owner).await? {
            return Ok(None);
        }
        let owned = store.for_user(owner).await?;
        let Some(session) = owned.get(&format!("session:{sid}")).await? else {
            return Ok(None);
        };
        if session["status"] == "deleted" {
            return Ok(None);
        }
        let help = owned.get(&format!("shared_help:{sid}")).await?;
        let Some(help) = help
            .as_ref()
            .and_then(HelpRequest::read)
            .filter(|help| help.id == request && help.status == HelpStatus::Pending)
        else {
            return Ok(None);
        };
        let open_days = settings().help_open_days;
        Ok(Some(Waiting {
            agent_id: agent.to_owned(),
            may_join: session["designer_hidden"] != true
                && staff_may_join(&session, Some(&help), open_days, now),
            ran_out: help.ran_out(&session, open_days, now).is_some(),
            request: help,
        }))
    })
}

/// A request whose time ran out while nobody took it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RanOut {
    pub owner_id: String,
    pub session_id: String,
    pub request_id: String,
}

/// What one pass did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Passed {
    pub reminded: usize,
    pub expired: usize,
    /// Requests whose alerts were cleared because nothing waits any more.
    pub gone: usize,
}

/// The hourly pass over every alert: a request whose time ran out goes to `end`, which ends it in
/// the chat owner's database as every other end does; one that no longer waits loses its alerts;
/// one nobody took is reminded of once. Each step stands alone, so a pass that stopped halfway or
/// runs twice repeats nothing. A chat that cannot be read is left for the next pass.
pub async fn pass<E, F>(store: &StorageStore, now: u64, end: E) -> Result<Passed>
where
    E: Fn(RanOut) -> F,
    F: Future<Output = Result<()>>,
{
    let mut done = Passed::default();
    let mut after = String::new();
    loop {
        let due = help_alerts::Due {
            expire_before: seconds(now),
            remind_before: None,
            after_session: &after,
            chats: PASS_CHATS,
        };
        let alerts = help_alerts::due(&store.app_pool, due).await?;
        let Some(last) = alerts.last() else {
            break;
        };
        after = last.session_id.clone();
        let mut requests: BTreeMap<(String, String), Vec<help_alerts::HelpAlert>> = BTreeMap::new();
        for alert in alerts {
            requests
                .entry((alert.session_id.clone(), alert.request_id.clone()))
                .or_default()
                .push(alert);
        }
        for ((session, _), alerts) in requests {
            if let Err(error) = look(store, now, &alerts, &end, &mut done).await {
                tracing::warn!(%error, chat = %session, "A help request could not be looked at");
            }
        }
    }
    if done.reminded > 0 {
        jobs::wake();
    }
    Ok(done)
}

/// One request of [`pass`], from its alerts.
async fn look<E, F>(
    store: &StorageStore,
    now: u64,
    alerts: &[help_alerts::HelpAlert],
    end: &E,
    done: &mut Passed,
) -> Result<()>
where
    E: Fn(RanOut) -> F,
    F: Future<Output = Result<()>>,
{
    let Some(one) = alerts.first() else {
        return Ok(());
    };
    let (session, request, owner) = (&one.session_id, &one.request_id, &one.owner_id);
    let Some(open) = waiting(store, owner, session, request, now).await? else {
        let mut tx = store.app_pool.begin().await?;
        help::clear(&mut tx, owner, session, request, seconds(now)).await?;
        tx.commit().await?;
        done.gone += 1;
        return Ok(());
    };
    if open.ran_out {
        // Ending it stages the event that clears the alerts.
        end(RanOut {
            owner_id: owner.clone(),
            session_id: session.clone(),
            request_id: request.clone(),
        })
        .await?;
        done.expired += 1;
        return Ok(());
    }
    let hours = i64::from(settings().help_reminder_hours);
    let asked = seconds(open.request.requested_at);
    let due = hours > 0 && seconds(now).saturating_sub(asked) >= hours * HOUR;
    if !due || !open.may_join || alerts.iter().any(|alert| alert.reminded_at.is_some()) {
        return Ok(());
    }
    let mut people = Vec::new();
    for alert in alerts {
        if staff_now(store, &alert.user_id, &open.agent_id).await? {
            people.push(alert.user_id.clone());
        }
    }
    if people.is_empty() {
        return Ok(());
    }
    let about = self::alert(
        session,
        &open.agent_id,
        owner,
        request,
        open.request.requested_at,
    );
    let mut tx = store.app_pool.begin().await?;
    if help::remind(&mut tx, &about, &people, seconds(now)).await? {
        done.reminded += 1;
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
#[path = "help_alerts_tests.rs"]
mod tests;
