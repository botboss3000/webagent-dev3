//! Tells the administrators which accounts a start left closed because their records cannot be read
//! (docs/account-databases.md, "An account that cannot be read").
use anyhow::Result;
use serde_json::json;
use webagent_accounts_host::AccountsStore;
use webagent_host_core::StoreCore;
use webagent_notifications::alerts;

/// The alert's kind, and the key under which the accounts it already named are remembered.
const KIND: &str = "account_unreadable";
/// Accounts one alert names, so that it stays within an alert's 512 characters.
const NAMED: usize = 5;
/// Accounts remembered, so that the memory stays within its row's limit.
const REMEMBERED: usize = 100;

/// One alert on the administrators' Notifications page when an account cannot be read that no
/// earlier alert covered, or when that alert was deleted for its age; otherwise a restart with the
/// same ones stays silent. A repaired account is forgotten,
/// so that it is named again if it breaks again.
///
/// # Errors
/// The accounts or the alerts cannot be read or written.
pub async fn report(store: &StoreCore, now: u64) -> Result<()> {
    let mut unreadable = store.accounts_repository().unreadable_accounts().await?;
    let pool = &store.app_pool;
    alerts::schema(pool).await?;
    let known = alerts::memory(pool, KIND).await?.unwrap_or_default();
    let told = |id: &str| {
        known["accounts"]
            .as_array()
            .is_some_and(|accounts| accounts.iter().any(|known| known == id))
    };
    // The new ones first: an alert names only a few.
    unreadable.sort_by_key(|id| told(id));
    let unseen = unreadable.first().is_some_and(|id| !told(id))
        && (unreadable.len() <= REMEMBERED
            || known["count"].as_u64() < u64::try_from(unreadable.len()).ok());
    let shown: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM admin_alerts WHERE kind=?)")
        .bind(KIND)
        .fetch_one(pool)
        .await?;
    let news = !unreadable.is_empty() && (unseen || !shown);
    let mut ids: Vec<&str> = unreadable.iter().map(String::as_str).collect();
    ids.truncate(REMEMBERED);
    ids.sort_unstable();
    let found = json!({"count": unreadable.len(), "accounts": ids});
    if !news && (known == found || (known.is_null() && unreadable.is_empty())) {
        return Ok(());
    }
    let now = i64::try_from(now).unwrap_or(i64::MAX);
    if news {
        let message = message(&unreadable);
        alerts::insert(&mut *pool.acquire().await?, KIND, "critical", &message, now).await?;
    }
    alerts::remember(pool, KIND, &found, now).await
}

/// By ID alone: alerts carry no usernames.
fn message(unreadable: &[String]) -> String {
    let mut named = unreadable[..unreadable.len().min(NAMED)].join(", ");
    if unreadable.len() > NAMED {
        named += &format!(" and {} more, listed in the log", unreadable.len() - NAMED);
    }
    format!(
        "Damaged account records, closed until repaired. Account IDs: {named}. Nothing in the \
         records was changed."
    )
}

#[cfg(test)]
mod tests {
    use super::message;

    #[test]
    fn the_longest_alert_fits() {
        let long = "a".repeat(64);
        let text = message(&vec![long; 1000]);
        assert!(text.chars().count() <= 512, "{}", text.chars().count());
        assert!(text.contains("995 more"));
    }
}
