//! Background compression upkeep for one account, run by the loop's cleanup worker with the
//! history trim: train the account's compression dictionary once it has enough records (and
//! again after they grow fourfold), and repack the history, messages and events of sessions
//! idle for the storage policy's `compress_idle_days` at `compression.idle_level` with the
//! current dictionary. `compress_marks` records each session's packing, so a session is
//! repacked again only after new rows or a new dictionary. Reads cost the same at any level.
#[cfg(test)]
use super::*;
#[cfg(test)]
use webagent_files_host_storage::compression_upkeep::DAY_SECONDS;
#[cfg(test)]
use webagent_files_host_storage::CompressionUpkeep;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn idle_sessions_are_repacked_once_with_the_trained_dictionary() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let mut tx = store.pool.begin().await.unwrap();
        for n in 0..1_100 {
            let item = json!({"type":"function_call_output","call_id":format!("call_{n}"),
                "output":format!("{{\"status\":\"ok\",\"path\":\"/code/src/module_{}.rs\",\"output\":\"{}\"}}", n % 40, "fn main() {}\\n".repeat(30))});
            store
                .insert_interaction(
                    &mut tx,
                    if n < 600 { "old" } else { "new" },
                    "r",
                    &format!("s{n}"),
                    &item,
                )
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
        let before: Vec<u8> = sqlx::query_scalar(
            "SELECT item FROM interactions WHERE session_id='old' ORDER BY seq LIMIT 1",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        let now = webagent_host_core::now() as i64;
        assert!(store.train_dictionary_when_due(now).await.unwrap());
        assert!(!store.train_dictionary_when_due(now).await.unwrap());
        // Nothing is idle yet; a week later both sessions are, and each is packed once.
        assert_eq!(store.repack_idle_sessions(7, now).await.unwrap(), 0);
        assert!(
            store
                .repack_idle_sessions(7, now + 8 * DAY_SECONDS)
                .await
                .unwrap()
                >= 1_000
        );
        assert_eq!(
            store
                .repack_idle_sessions(7, now + 8 * DAY_SECONDS)
                .await
                .unwrap(),
            0
        );
        let after: Vec<u8> = sqlx::query_scalar(
            "SELECT item FROM interactions WHERE session_id='old' ORDER BY seq LIMIT 1",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert!(after.len() < before.len());
        assert_eq!(
            store.unseal(&after).unwrap(),
            store.unseal(&before).unwrap()
        );
    }
}
