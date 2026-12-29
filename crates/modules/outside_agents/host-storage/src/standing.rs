//! How a connection stands now: its own record, then the person's present rights.
use crate::store::{connection, connection_of, digest, end};
use anyhow::Result;
use webagent_access::{outside_access::Settings, Principal};
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore, CapabilityStore};
use webagent_accounts_host::AccountsStore;
use webagent_outside_agents::{
    raised, same_resource, Address, Basis, Connection, EndReason, Pause, Standing, Way,
};
use webagent_storage_host::{agent_short_names, StorageStore};

/// `last_used_at` is written at most this often.
const USED_EVERY: i64 = 5 * 60;

/// What a person may do on an agent through one way at this moment.
pub enum Rights {
    Open,
    Paused(Pause),
    /// A connection resting on this basis is over.
    Lost(EndReason),
}

/// The connection of an access token presented at the address `resource`. `None` for a token
/// that is unknown, over its time or made at another address: the three look the same from
/// outside.
pub async fn check(
    store: &StorageStore,
    token: &str,
    resource: &str,
    now: i64,
) -> Result<Option<Standing>> {
    // A process that starts before the API adds a column must see the table's current shape on
    // its next read, not a cached `SELECT *` statement prepared before the migration.
    let row = sqlx::query(
        "SELECT c.* FROM outside_tokens t JOIN outside_connections c ON c.id=t.connection_id \
         WHERE t.token_hash=? AND t.kind='access' AND t.expires_at>?",
    )
    .persistent(false)
    .bind(digest(token))
    .bind(now)
    .fetch_optional(&store.app_pool)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let connection = connection_of(store, &row)?;
    if !same_resource(&connection.resource, resource) {
        return Ok(None);
    }
    let standing = standing(store, connection, now).await?;
    if let Standing::Open(connection) = &standing {
        note_use(store, connection, now).await;
    }
    Ok(Some(standing))
}

/// The same check without a token, for a run before each of its steps and for an open stream.
/// An unknown id counts as ended.
pub async fn still_open(store: &StorageStore, id: &str, now: i64) -> Result<Standing> {
    match connection(store, id).await? {
        Some(connection) => standing(store, connection, now).await,
        None => Ok(Standing::Ended(EndReason::Expired)),
    }
}

/// Whether work that a connection caused earlier may start now.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Carried {
    /// For this connection: the one that caused it, or the person's newest one of its line.
    On(Box<Connection>),
    /// Not while a switch is off or the person may not use the agent.
    Paused,
    /// The 30 days are over and the person has not connected the app again yet.
    Expired,
    /// Never: the connection ended for another reason, or nobody knows it any more.
    Ended,
}

/// The connection that work which connection `id` caused earlier starts under now (a notice, an
/// automation): itself while open; after its 30 days the person's newest open one of the same
/// line; none when it ended for any other reason.
pub async fn carried_on(store: &StorageStore, id: &str, now: i64) -> Result<Carried> {
    let Some(first) = connection(store, id).await? else {
        return Ok(Carried::Ended);
    };
    match standing(store, first.clone(), now).await? {
        Standing::Open(connection) => return Ok(Carried::On(connection)),
        Standing::Paused(_) => return Ok(Carried::Paused),
        Standing::Ended(EndReason::Expired) => {}
        Standing::Ended(_) => return Ok(Carried::Ended),
    }
    let row = sqlx::query(
        "SELECT * FROM outside_connections WHERE user_id=? AND agent_id=? AND way=? AND line_id=? \
         AND ended_at IS NULL AND expires_at>? ORDER BY created_at DESC,rowid DESC LIMIT 1",
    )
    .persistent(false)
    .bind(&first.user_id)
    .bind(&first.agent_id)
    .bind(first.way.as_str())
    .bind(&first.line_id)
    .bind(now)
    .fetch_optional(&store.app_pool)
    .await?;
    let Some(row) = row else {
        return Ok(Carried::Expired);
    };
    Ok(
        match standing(store, connection_of(store, &row)?, now).await? {
            Standing::Open(connection) => Carried::On(connection),
            Standing::Paused(_) => Carried::Paused,
            Standing::Ended(_) => Carried::Ended,
        },
    )
}

/// How `connection` stands, ending it here when its basis is gone.
pub async fn standing(store: &StorageStore, connection: Connection, now: i64) -> Result<Standing> {
    if let Some(reason) = connection.over(now) {
        return Ok(Standing::Ended(reason));
    }
    if !address_leads(store, &connection.resource, &connection.agent_id).await? {
        let reason = EndReason::AddressChanged;
        end(store, &connection.id, reason, now).await?;
        return Ok(Standing::Ended(reason));
    }
    let rights = rights(
        store,
        &connection.user_id,
        &connection.agent_id,
        connection.way,
        &connection.basis,
    )
    .await?;
    Ok(match rights {
        Rights::Open => Standing::Open(Box::new(connection)),
        Rights::Paused(pause) => Standing::Paused(pause),
        Rights::Lost(reason) => {
            end(store, &connection.id, reason, now).await?;
            Standing::Ended(reason)
        }
    })
}

/// Whether the address `resource` still leads to `agent`: the common one always does, one with a
/// name while the agent has that name.
pub async fn address_leads(store: &StorageStore, resource: &str, agent: &str) -> Result<bool> {
    Ok(match Address::of_resource(resource) {
        Some(Address::Common) => true,
        Some(Address::Mcp(name) | Address::A2a(name)) => {
            let now = agent_short_names::agent_of(&store.app_pool, &name).await?;
            now.as_deref() == Some(agent)
        }
        None => false,
    })
}

/// The live rights, read anew each time: the account, the app-wide switch, the access to the
/// agent, the level the person was shown and the level's switch, in this order. A read that
/// fails is an error, never "no access".
pub async fn rights(
    store: &StorageStore,
    user: &str,
    agent: &str,
    way: Way,
    basis: &Basis,
) -> Result<Rights> {
    let account_changed = Ok(Rights::Lost(EndReason::AccountChanged));
    let Some(account) = store.account_by_id(user).await? else {
        return account_changed;
    };
    let principal = Principal::from_account(&account)?;
    if !principal.active()
        || principal.test_account
        || account["is_approved"] != true
        || account["generation"].as_str() != Some(basis.generation.as_str())
    {
        return account_changed;
    }
    if !Settings::live(&store.read_access_policy()?).enabled {
        return Ok(Rights::Paused(Pause::AppOff));
    }
    if only_designer(
        webagent_configuration::designer::assigned().as_deref(),
        agent,
    ) {
        return Ok(Rights::Paused(Pause::NoAccess));
    }
    let access = match store.live_access(user, agent).await {
        Ok(access) => access,
        Err(error) => {
            return match error.downcast_ref::<sqlx::Error>() {
                // The agent is gone.
                None | Some(sqlx::Error::RowNotFound) => Ok(Rights::Paused(Pause::NoAccess)),
                Some(_) => Err(error),
            };
        }
    };
    if !access.admitted() {
        return Ok(Rights::Paused(Pause::NoAccess));
    }
    let level = &access.capability_level;
    let administrator = access.principal.administrator();
    // The order of levels is needed only when the level is another one than at Allow.
    let order = if level.id == basis.level {
        Vec::new()
    } else {
        store.capability_levels(agent).await?.order
    };
    if raised(basis, &level.id, administrator, &order) {
        return Ok(Rights::Lost(EndReason::LevelRaised));
    }
    Ok(if way.open_in(&level.outside_access) {
        Rights::Open
    } else {
        Rights::Paused(Pause::LevelOff)
    })
}

/// The app's Designer agent is used from the Chat designer alone (docs/designer-agent.md): outside
/// agents get the answer of an agent they may not use.
fn only_designer(designer: Option<&str>, agent: &str) -> bool {
    designer == Some(agent)
}

/// "Last used" is only shown to the person, so a failed write does not refuse the call.
async fn note_use(store: &StorageStore, connection: &Connection, now: i64) {
    if connection
        .last_used_at
        .is_some_and(|at| now < at + USED_EVERY)
    {
        return;
    }
    let written = sqlx::query("UPDATE outside_connections SET last_used_at=? WHERE id=?")
        .bind(now)
        .bind(&connection.id)
        .execute(&store.app_pool)
        .await;
    if let Err(error) = written {
        tracing::warn!(%error, "could not record the use of an outside connection");
    }
}

#[cfg(test)]
mod tests {
    use super::only_designer;

    #[test]
    fn only_the_assigned_designer_is_closed_to_outside_agents() {
        assert!(only_designer(Some("designer"), "designer"));
        assert!(!only_designer(Some("designer"), "helper"));
        assert!(!only_designer(None, "designer"));
    }
}
