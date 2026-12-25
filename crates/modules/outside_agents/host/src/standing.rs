//! How a connection stands now: its own record, then the person's present rights.
use crate::store::{connection, connection_of, digest, end};
use anyhow::Result;
use webagent_access::{outside_access::Settings, Principal};
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore, CapabilityStore};
use webagent_accounts_host::AccountsStore;
use webagent_outside_agents::{raised, Basis, Connection, EndReason, Pause, Standing, Way};
use webagent_storage_host::StorageStore;

/// `last_used_at` is written at most this often.
const USED_EVERY: i64 = 5 * 60;

/// What a person may do on an agent through one way at this moment.
pub(crate) enum Rights {
    Open,
    Paused(Pause),
    /// A connection resting on this basis is over.
    Lost(EndReason),
}

/// The connection of an access token presented at the address of `agent` and `way`. `None` for
/// a token that is unknown, over its time or made for another agent or way: the three look the
/// same from outside.
pub async fn check(
    store: &StorageStore,
    token: &str,
    agent: &str,
    way: Way,
    now: i64,
) -> Result<Option<Standing>> {
    let row = sqlx::query(
        "SELECT c.* FROM outside_tokens t JOIN outside_connections c ON c.id=t.connection_id \
         WHERE t.token_hash=? AND t.kind='access' AND t.expires_at>? AND c.agent_id=? AND c.way=?",
    )
    .bind(digest(token))
    .bind(now)
    .bind(agent)
    .bind(way.as_str())
    .fetch_optional(&store.app_pool)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let standing = standing(store, connection_of(store, &row)?, now).await?;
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

/// The connection that work which connection `id` caused earlier starts under now (a notice, an
/// automation): itself while open or paused; after its 30 days the person's newest open one of
/// the same line; none when it ended for any other reason, and the work does not start.
pub async fn carried_on(store: &StorageStore, id: &str, now: i64) -> Result<Option<Connection>> {
    let Some(first) = connection(store, id).await? else {
        return Ok(None);
    };
    match standing(store, first.clone(), now).await? {
        Standing::Open(_) | Standing::Paused(_) => return Ok(Some(first)),
        Standing::Ended(EndReason::Expired) => {}
        Standing::Ended(_) => return Ok(None),
    }
    let row = sqlx::query(
        "SELECT * FROM outside_connections WHERE user_id=? AND agent_id=? AND way=? AND line_id=? \
         AND ended_at IS NULL AND expires_at>? ORDER BY created_at DESC,rowid DESC LIMIT 1",
    )
    .bind(&first.user_id)
    .bind(&first.agent_id)
    .bind(first.way.as_str())
    .bind(&first.line_id)
    .bind(now)
    .fetch_optional(&store.app_pool)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let next = connection_of(store, &row)?;
    Ok(match standing(store, next.clone(), now).await? {
        Standing::Open(_) | Standing::Paused(_) => Some(next),
        Standing::Ended(_) => None,
    })
}

/// How `connection` stands, ending it here when its basis is gone.
pub(crate) async fn standing(
    store: &StorageStore,
    connection: Connection,
    now: i64,
) -> Result<Standing> {
    if let Some(reason) = connection.over(now) {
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

/// The live rights, read anew each time: the account, the app-wide switch, the access to the
/// agent, the level the person was shown and the level's switch, in this order. A read that
/// fails is an error, never "no access".
pub(crate) async fn rights(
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
