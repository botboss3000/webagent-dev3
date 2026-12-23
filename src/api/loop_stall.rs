//! LOOP-STALL: a run whose loop stopped heartbeating says so in its chat. The API process is
//! alive when the loop is not, so it writes one notice per running run; the engine's own notice
//! (same `notice:<run>` id) replaces it on a pause and removes it when the run settles.
use super::{json, App};
use crate::store::StoreRootExt;
use std::time::{Duration, Instant};
use webagent_storage::ScopedCodec as _;

/// Sampled this often; the readiness rule is the same one `/health/ready` uses.
const SWEEP_SECONDS: u64 = 10;
/// A stall must last this long before it is reported: a restart or drain can legitimately take
/// a few seconds and is not worth a notice.
const GRACE_SECONDS: u64 = 30;

pub(crate) async fn service(app: App) {
    let mut stalled_since: Option<Instant> = None;
    loop {
        match app.store.loops_ready().await {
            Ok(Some(_)) => {
                // Back to serving: a notice this sweep wrote must not outlive the stall.
                if stalled_since.take().is_some() {
                    if let Err(error) = clear_stalled(&app).await {
                        tracing::warn!(%error, "Loop stall notices were not cleared");
                    }
                }
            }
            Ok(None) => {
                let since = *stalled_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= Duration::from_secs(GRACE_SECONDS) {
                    if let Err(error) = notice_stalled(&app).await {
                        tracing::warn!(%error, "Loop stall notices failed");
                    }
                }
            }
            Err(error) => tracing::warn!(%error, "Loop readiness read failed"),
        }
        tokio::time::sleep(Duration::from_secs(SWEEP_SECONDS)).await;
    }
}

/// Remove the stall notices this sweep wrote, by their exact bytes so an engine pause notice
/// written for the same run in the meantime is never deleted.
async fn clear_stalled(app: &App) -> anyhow::Result<()> {
    for user in users() {
        if let Err(error) = clear_user(app, &user).await {
            tracing::warn!(%error, %user, "Loop stall notice was not cleared");
        }
    }
    Ok(())
}

async fn clear_user(app: &App, user: &str) -> anyhow::Result<()> {
    let store = app.store.for_user(user).await?;
    let rows: Vec<(String, Vec<u8>)> =
        sqlx::query_as("SELECT id,content FROM chat WHERE role='notice'")
            .fetch_all(&store.pool)
            .await?;
    for (id, content) in rows {
        let Ok(value) = store.unseal(&content) else {
            continue;
        };
        if value["status"] == "stalled" {
            sqlx::query("DELETE FROM chat WHERE id=? AND role='notice' AND content=?")
                .bind(&id)
                .bind(&content)
                .execute(&store.pool)
                .await?;
        }
    }
    Ok(())
}

/// One notice for every running run of every account. `DO NOTHING` keeps a run's notice stable
/// across sweeps; the engine writes or deletes `notice:<run>` when the run pauses or settles.
async fn notice_stalled(app: &App) -> anyhow::Result<()> {
    for user in users() {
        if let Err(error) = notice_user(app, &user).await {
            tracing::warn!(%error, %user, "Loop stall notice skipped");
        }
    }
    Ok(())
}

async fn notice_user(app: &App, user: &str) -> anyhow::Result<()> {
    let store = app.store.for_user(user).await?;
    let runs: Vec<(String, String)> =
        sqlx::query_as("SELECT id,session_id FROM run_index WHERE status='running'")
            .fetch_all(&store.pool)
            .await?;
    for (run, session) in runs {
        let content = json!({
            "status": "stalled",
            "error": "The agent loop is not responding",
            "detail": "No loop heartbeat for at least 30 s. Your message and its progress are \
                       saved; the runtime restarts on its own.",
            "guidance": "Wait for the restart, then try again if this chat does not resume."});
        sqlx::query(
            "INSERT INTO chat(id,session_id,run_id,role,content,created_at) \
             VALUES(?,?,?,'notice',?,strftime('%s','now')) ON CONFLICT(id) DO NOTHING",
        )
        .bind(format!("notice:{run}"))
        .bind(&session)
        .bind(&run)
        .bind(store.encode_user_record(&content)?)
        .execute(&store.pool)
        .await?;
    }
    Ok(())
}

/// Accounts are the `user_data/<user>` folders of the state tree; a vanished one is skipped.
fn users() -> Vec<String> {
    let root = webagent_configuration::paths::state().join("user_data");
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut users: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
        .collect();
    users.sort();
    users
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_running_run_gets_one_stall_notice() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let user = app.store.for_user("admin").await.unwrap();
        sqlx::query(
            "INSERT INTO run_index(id,session_id,status,updated_at,enqueue_seq,lease_epoch,\
             lease_owner,lease_expires_at) VALUES('run-1','session-1','running',0,1,1,'owner',0)",
        )
        .execute(&user.pool)
        .await
        .unwrap();
        notice_user(&app, "admin").await.unwrap();
        notice_user(&app, "admin").await.unwrap();
        let rows: Vec<(String, Vec<u8>)> =
            sqlx::query_as("SELECT id,content FROM chat WHERE id='notice:run-1'")
                .fetch_all(&user.pool)
                .await
                .unwrap();
        assert_eq!(rows.len(), 1);
        let content = user.unseal(&rows[0].1).unwrap();
        assert_eq!(content["status"], "stalled");
        assert!(content["error"]
            .as_str()
            .unwrap()
            .contains("not responding"));
        // The loop serving again removes only the stall notice it wrote.
        clear_user(&app, "admin").await.unwrap();
        let left: i64 = sqlx::query_scalar("SELECT count(*) FROM chat WHERE id='notice:run-1'")
            .fetch_one(&user.pool)
            .await
            .unwrap();
        assert_eq!(left, 0);
        // A reader holding that card is told it is gone at its next read.
        let held = vec!["notice:run-1".to_owned()];
        use webagent_chat_host_storage::HeldNotices;
        let missing = user.chat_missing_notices("session-1", &held).await.unwrap();
        assert_eq!(missing, held);
    }
}
