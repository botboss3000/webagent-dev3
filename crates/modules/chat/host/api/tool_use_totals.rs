//! The administrator's tool-use totals over every user (`webagent_storage::tool_use`), shown on
//! the Abilities page. Once an hour the API copies the per-day counts of each account whose
//! database changed since its last pass into the application database, drops rows older than
//! 30 days and records when it finished. The page's read sums that one table and never opens an
//! account's database.
use crate::{now, App};
use std::time::Duration;
use webagent_storage::tool_use;

/// The pass's name in the account change watch (`StorageStore::changed_user_ids`).
const SCAN: &str = "tool_use_totals";

/// One pass: copy each changed account's last 30 days, prune, and record the finish with the
/// number of accounts that failed. Returns the accounts it opened. An account that fails is
/// logged and left unmarked, so the next pass tries it again; it does not hold back the finish,
/// so one damaged account never freezes every user's totals. A pass cut short by shutdown
/// records nothing, so the next start runs it again soon.
pub(crate) async fn pass(app: &App) -> anyhow::Result<Vec<String>> {
    let today = tool_use::day(now() as i64);
    let mut opened = Vec::new();
    let mut applied = Vec::new();
    let mut failed = 0_i64;
    let mut stopped = false;
    for (id, mut mark) in app.store.changed_user_ids(SCAN).await? {
        if app.stop.is_cancelled() {
            stopped = true;
            break;
        }
        let path = app
            .store
            .root
            .join("user_data")
            .join(&id)
            .join(format!("{id}.db"));
        if !path.exists() {
            // An account that never stored anything has no database; opening one would create it.
            continue;
        }
        opened.push(id.clone());
        let copied = async {
            let store = app.store.for_user(&id).await?;
            // After opening (which can touch the log) and before reading: a write during the
            // read moves the mark, so the next pass copies the account again.
            mark = app.store.wal_mark(&id);
            tool_use::copy_account(&app.store.app_pool, &store.pool, &id, today).await
        }
        .await;
        match copied {
            Ok(_) => applied.push((id, mark)),
            Err(error) => {
                failed += 1;
                tracing::error!(account = %id, %error, "Tool-use totals: account not read, retried next pass");
            }
        }
    }
    crate::store::StorageStore::mark_seen(SCAN, applied)?;
    tool_use::prune(&app.store.app_pool, today).await?;
    if !stopped {
        tool_use::record_pass(&app.store.app_pool, now() as i64, failed).await?;
    }
    Ok(opened)
}

/// The hourly loop. It waits from the last recorded pass, not from the start: a release
/// restarts the API several times an hour, and a due pass runs a few minutes after a start
/// (`tool_use::next_wait`).
pub(crate) async fn service(app: App) {
    loop {
        let last = tool_use::last_pass(&app.store.app_pool)
            .await
            .unwrap_or(None)
            .map(|pass| pass.finished_at);
        let wait = tool_use::next_wait(last, now() as i64);
        tokio::select! {
            _ = app.stop.cancelled() => break,
            _ = tokio::time::sleep(Duration::from_secs(wait.unsigned_abs())) => {}
        }
        if pass(&app).await.is_err() {
            tracing::error!("Tool-use totals deferred");
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use serde_json::json;
    use webagent_accounts_host::AccountsStore;

    #[tokio::test]
    async fn the_pass_opens_only_changed_accounts_and_the_read_opens_none() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        // A new account has a random id: the change watch's records are process-wide.
        let created = app
            .store
            .create_user_account("totalswatch", "fixture-only-password-hash")
            .await
            .unwrap();
        let id = created["user_id"].as_str().unwrap().to_owned();
        let account = app.store.for_user(&id).await.unwrap();
        let counts: tool_use::Counts =
            [("file_write".to_owned(), [1, 0, 0, 2, 0, 1, 1, 0, 0])].into();
        // Yesterday's use: the totals count whole days before today.
        let yesterday = now() as i64 - 86_400;
        let mut tx = account.pool.begin().await.unwrap();
        tool_use::add_run(&mut tx, "shared_default", &counts, yesterday)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        // The change watch learns of a write from file events, a moment later (as in the scan tests).
        let settle = || tokio::time::sleep(Duration::from_millis(100));
        settle().await;
        assert!(pass(&app).await.unwrap().contains(&id));
        // A pass records its finish, which the next start waits from.
        let last = tool_use::last_pass(&app.store.app_pool)
            .await
            .unwrap()
            .unwrap();
        assert!(last.finished_at >= now() as i64 - 60);
        assert_eq!(last.failed, 0);
        settle().await;
        // Unchanged since it was copied: not opened again.
        assert!(!pass(&app).await.unwrap().contains(&id));
        let today = tool_use::day(now() as i64);
        // One other person's use is hidden from the administrator.
        let seen = tool_use::totals(&app.store.app_pool, "shared_default", "admin", today)
            .await
            .unwrap();
        assert_eq!(seen["7"]["file_write"], json!({"hidden":true}));
        // The account's owner alone sees their own totals.
        let own = tool_use::totals(&app.store.app_pool, "shared_default", &id, today)
            .await
            .unwrap();
        assert_eq!(own["30"]["file_write"]["repeat_held"], 2);
        // A new run is a write: the next pass copies the account again.
        let mut tx = account.pool.begin().await.unwrap();
        tool_use::add_run(&mut tx, "shared_default", &counts, yesterday)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        settle().await;
        assert!(pass(&app).await.unwrap().contains(&id));
        let own = tool_use::totals(&app.store.app_pool, "shared_default", &id, today)
            .await
            .unwrap();
        assert_eq!(own["30"]["file_write"]["repeat_held"], 4);
    }
}
