//! Sign-in from a client's own website, on the app's state (docs/website-sign-in.md).
pub mod connection;
pub mod credential;
pub mod identify;

use anyhow::Result;
use appcore_client_pass::{Limits, ValidLimits};
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_accounts::groups::AccountsId;
use webagent_accounts_host::group_accounts::GroupAccounts;
use webagent_app_state::App;

fn limits(app: &App) -> Result<ValidLimits> {
    Ok(Limits::from_policy(&app.store.read_access_policy()?)?)
}

fn seconds(now: u64) -> i64 {
    i64::try_from(now).unwrap_or(i64::MAX)
}

/// Whether the website chat of an agent with the accounts `group` asks its page for a pass.
/// Accounts that cannot be read take none: the page then shows what it shows without one.
pub async fn offered(app: &App, group: &AccountsId) -> bool {
    if group.is_app() {
        return false;
    }
    let on = async {
        let accounts = GroupAccounts::open(&app.store, group.clone()).await?;
        let connection = accounts.repository().client_connection().await?;
        anyhow::Ok(connection.is_some_and(|connection| connection.enabled))
    };
    on.await.unwrap_or_else(|error| {
        tracing::warn!(%error, "Whether a website signs people in could not be read");
        false
    })
}
