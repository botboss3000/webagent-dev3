//! Guest rules the embed pages and registration share: how long a guest's chats are kept, which
//! agent a new guest arrives for, and forgetting a visitor.
#[allow(unused_imports)]
use crate::*;

/// Days a guest's chats with `agent` are kept after last use, and how long its guests stay
/// signed in: the owner's tier `guest_retention_days`, or
/// `request_limits.default_guest_retention_days` on an administrator's agent, under a plan
/// that sets none, or once the agent or its owner is gone. An owner tier that cannot be read is
/// an error, never the default, so a longer plan's chats are not removed early.
pub async fn guest_retention_days(app: &App, agent: &str) -> anyhow::Result<u32> {
    let default = crate::request_limits::limits(app).default_guest_retention_days;
    let owner: Option<String> =
        sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
            .bind(agent)
            .fetch_optional(&app.store.app_pool)
            .await?;
    let Some(account) = (match owner {
        Some(owner) => app.store.account_by_id(&owner).await?,
        None => None,
    }) else {
        return Ok(default);
    };
    let tier_id = access::Principal::from_account(&account)?.tier_id;
    let tier = app
        .store
        .entitlement_tier(&tier_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Agent owner's tier unavailable"))?;
    Ok(webagent_accounts::guest_retention::retention_days(
        tier.owner_limits.guest_retention_days,
        tier.id == access::ADMINISTRATOR_TIER,
        default,
    ))
}

/// The guest rules of `agent` for a new guest (`docs/person-limits.md`, "Guest limits"), shared
/// by the app and its widgets: the owner's tier ceiling (none on an administrator's agent), the
/// agent's own New guests per day, and whether it is an administrator's agent. `None` when the
/// agent takes no new guests: unknown or not active, an unreadable owner tier, Registered as its
/// choice, or (for an app link, `app_link`) a link that is not open to visitors.
pub async fn guest_target(
    app: &App,
    agent: &str,
    app_link: bool,
) -> std::result::Result<Option<webagent_accounts::GuestTarget>, ApiError> {
    let days = crate::request_limits::limits(app).default_guest_retention_days;
    Ok(guest_target_of(&app.store, days, agent, app_link).await?)
}

/// The guest rules for somebody opening an invitation to a chat of `agent`. The invitation stands
/// in for the Share link only; everything else holds: open registration, an active agent that
/// takes visitors, a plan that allows them, and every cap counted when the guest is made.
pub async fn invited_guest_target(
    app: &App,
    agent: &str,
) -> std::result::Result<Option<webagent_accounts::GuestTarget>, ApiError> {
    if crate::registration::mode(app).await? != "public_registered" {
        return Ok(None);
    }
    let plan_allows = agent_owner_tier(app, agent)
        .await?
        .1
        .is_some_and(|tier| tier.owner_limits.allows_public_visitors());
    if !plan_allows {
        return Ok(None);
    }
    guest_target(app, agent, false).await
}

/// [`guest_target`] for a caller with only the store; `default_days` is
/// `request_limits.default_guest_retention_days`.
pub async fn guest_target_of(
    store: &Store,
    default_days: u32,
    agent: &str,
    app_link: bool,
) -> anyhow::Result<Option<webagent_accounts::GuestTarget>> {
    let Ok(scoped) = store.for_agent(agent).await else {
        return Ok(None);
    };
    let found: Option<(String, String)> =
        sqlx::query_as("SELECT status,accounts_id FROM agents WHERE id=?")
            .bind(agent)
            .fetch_optional(&scoped.agent_pool)
            .await?;
    // A guest of the app is nobody to an agent with accounts of its own.
    if found.is_none_or(|(status, accounts)| {
        status != "active" || accounts != webagent_accounts::account_database::APP_ACCOUNTS
    }) {
        return Ok(None);
    }
    let Some(tier) = owner_tier_of(store, agent).await?.1 else {
        return Ok(None);
    };
    // The rules `membership_from` applies to a visitor.
    let policy = scoped.access_repository().member_access(agent).await?;
    if !policy.visitor_access
        || app_link && !policy.link_open(agent, tier.owner_limits.allows_public_visitors())
    {
        return Ok(None);
    }
    let administrator = tier.id == access::ADMINISTRATOR_TIER;
    let own_cap = scoped
        .get(&format!("agent:{agent}:embed"))
        .await?
        .and_then(|value| value["config"]["new_guests_per_day"].as_u64())
        .and_then(|cap| u32::try_from(cap).ok());
    Ok(Some(webagent_accounts::GuestTarget {
        agent: agent.to_owned(),
        tier_ceiling: if administrator {
            None
        } else {
            tier.owner_limits.new_guests_per_agent_per_day
        },
        own_cap,
        app_wide: administrator,
        retention_days: webagent_accounts::guest_retention::retention_days(
            tier.owner_limits.guest_retention_days,
            administrator,
            default_days,
        ),
    }))
}

/// Removes a deleted guest's widget resume tokens and the credentials each keeps (found by the
/// plain `embed_resume` index). Returns how many tokens went.
pub async fn forget_visitor(app: &App, user: &str) -> anyhow::Result<u64> {
    let keys: Vec<String> = sqlx::query_scalar("SELECT key FROM embed_resume WHERE user_id=?")
        .bind(user)
        .fetch_all(&app.store.app_pool)
        .await?;
    for key in &keys {
        if let Some(record) = app.store.get(key).await? {
            for credential in record["credentials"].as_array().into_iter().flatten() {
                if let Some(credential) = credential.as_str() {
                    app.store.delete(credential).await?;
                }
            }
        }
        app.store.delete(key).await?;
        sqlx::query("DELETE FROM embed_resume WHERE key=?")
            .bind(key)
            .execute(&app.store.app_pool)
            .await?;
    }
    Ok(keys.len() as u64)
}

/// The agent's owner and their effective tier, for widget routes without a signed-in caller.
/// An unknown or unreadable tier gives `None`, which never serves (fail closed).
pub async fn agent_owner_tier(
    app: &App,
    agent: &str,
) -> anyhow::Result<(String, Option<access::Tier>)> {
    owner_tier_of(&app.store, agent).await
}

async fn owner_tier_of(
    store: &Store,
    agent: &str,
) -> anyhow::Result<(String, Option<access::Tier>)> {
    let owner: String = sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
        .bind(agent)
        .fetch_one(&store.app_pool)
        .await?;
    // An owner is always among the app's own accounts.
    let tier = match store.accounts_repository().account_state(&owner).await? {
        Some(account) => {
            let tier_id = access::Principal::from_account(&account)?.tier_id;
            store.entitlement_tier(&tier_id).await.ok().flatten()
        }
        None => None,
    };
    Ok((owner, tier))
}
