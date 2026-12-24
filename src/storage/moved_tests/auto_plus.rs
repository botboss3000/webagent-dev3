//! The run save's Auto-plus record changes (docs/auto-plus.md, engine `runtime::auto_plus`):
//! applied in the run's own transaction after its fences, never stored on the run.
#[allow(unused_imports)]
use super::*;
#[cfg(test)]
mod tests {
    use super::*;

    async fn fixture() -> (tempfile::TempDir, Store, Value) {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put("session:s", &json!({"id":"s","agent_id":"shared_default"}))
            .await
            .unwrap();
        let mut run = json!({"id":"r","session_id":"s","agent_id":"shared_default",
            "status":"queued","run_revision":0,"lease_epoch":0,"generation":"fixture","input":[]});
        store
            .save_run(&mut run, "run_status", &json!({}))
            .await
            .unwrap();
        (root, store, run)
    }

    fn failure() -> Value {
        json!([{"op":"failure","task":"req:m1","step":"shell||cargo test",
            "error":{"key":"e1","exact":"x1","class":"rustc:E0308"}}])
    }

    async fn step_count(store: &Store) -> Value {
        store.get("auto_plus:s").await.unwrap().unwrap()["steps"]["shell||cargo test"]["n"].clone()
    }

    /// A build job followed in the background counts at its end once, and only while the chat
    /// still counts: not after a session stop made it quiet, not once the chat left Auto, and
    /// not once a model was picked for the chat.
    #[tokio::test]
    async fn a_background_job_end_counts_only_while_the_chat_still_counts() {
        use webagent_engine::runtime::auto_plus::job_ended;
        let (_root, store, _run) = fixture().await;
        let task = json!({"session_id":"s","auto_plus":{"counting":true,"task":"req:m1"}});
        let pending = json!({"arguments":{"action":"check","check":"test:engine"}});
        let failed = |job: &str| {
            json!({"output":{"job_id":job,"status":"failed","failure_kind":"test",
                "failing_tests":["runtime::x::y"],
                "failure_line":"thread 'runtime::x::y' panicked at src/x.rs:9:9:"}})
        };
        let count = |store: &Store| {
            let store = store.clone();
            async move {
                store
                    .get("auto_plus:s")
                    .await
                    .unwrap()
                    .map_or(json!(0), |record| {
                        record["steps"]["job|check|test:engine"]["n"].clone()
                    })
            }
        };
        // No record yet: the job's end creates it, and the same job counts once.
        job_ended(&store, &task, &pending, &failed("j1")).await;
        job_ended(&store, &task, &pending, &failed("j1")).await;
        assert_eq!(count(&store).await, 1);
        // A session stop made the task quiet.
        let mut quiet = task.clone();
        quiet["quiet"] = json!(true);
        job_ended(&store, &quiet, &pending, &failed("j2")).await;
        assert_eq!(count(&store).await, 1);
        // The person moved the chat to Ask while the job ran.
        store
            .put(
                "session_mode:s",
                &json!({"execution_mode":"ask","revision":1}),
            )
            .await
            .unwrap();
        job_ended(&store, &task, &pending, &failed("j3")).await;
        assert_eq!(count(&store).await, 1);
        // Back on Auto it counts again; a model picked for the chat stops it once more.
        store
            .put(
                "session_mode:s",
                &json!({"execution_mode":"auto","revision":2}),
            )
            .await
            .unwrap();
        job_ended(&store, &task, &pending, &failed("j4")).await;
        assert_eq!(count(&store).await, 2);
        store
            .put(
                "session_chat_controls:s",
                &json!({"entry_id":"two","revision":1}),
            )
            .await
            .unwrap();
        job_ended(&store, &task, &pending, &failed("j5")).await;
        assert_eq!(count(&store).await, 2);
    }

    #[tokio::test]
    async fn staged_counts_commit_with_the_run_and_a_fenced_save_applies_none() {
        let (_root, store, mut run) = fixture().await;
        run["_auto_plus_write"] = failure();
        store
            .save_run(&mut run, "run_status", &json!({}))
            .await
            .unwrap();
        assert!(run.get("_auto_plus_write").is_none());
        let stored = store.get("run:r").await.unwrap().unwrap();
        assert!(
            stored.get("_auto_plus_write").is_none(),
            "never stored on the run"
        );
        assert_eq!(step_count(&store).await, 1);
        // A stale save is refused by its fence: its counts are dropped, not kept for later.
        let mut stale = run.clone();
        stale["run_revision"] = json!(999);
        stale["_auto_plus_write"] = failure();
        assert!(store
            .save_run(&mut stale, "run_status", &json!({}))
            .await
            .is_err());
        assert!(stale.get("_auto_plus_write").is_none());
        assert_eq!(step_count(&store).await, 1);
        // The next good save counts again.
        run["_auto_plus_write"] = failure();
        store
            .save_run(&mut run, "run_status", &json!({}))
            .await
            .unwrap();
        assert_eq!(step_count(&store).await, 2);
    }

    /// The per-step cost of counting (Review desk, 12-23): a step that counts reads the chat's
    /// record and writes it back. Timed here on a real SQLite store, each write in its own
    /// transaction (the run save folds it into its own, so this is an upper bound). Prints the
    /// mean into the check log; fails only far above it.
    #[tokio::test]
    async fn counting_costs_one_small_read_and_write_per_step() {
        use webagent_engine::runtime::auto_plus::job_ended;
        let (_root, store, _run) = fixture().await;
        let task = json!({"session_id":"s","auto_plus":{"counting":true,"task":"req:m1"}});
        let pending = json!({"arguments":{"action":"check","check":"test:engine"}});
        let failed = json!({"output":{"job_id":"j","status":"failed","failure_kind":"test",
            "failing_tests":["runtime::x::y"],"failure_line":"panicked at src/x.rs:9:9:"}});
        job_ended(&store, &task, &pending, &failed).await;
        let rounds = 1000u32;
        let start = std::time::Instant::now();
        for _ in 0..rounds {
            let record = store.get("auto_plus:s").await.unwrap().unwrap();
            store.put("auto_plus:s", &record).await.unwrap();
        }
        let mean = start.elapsed() / rounds;
        eprintln!("AUTO_PLUS_STEP_COST mean read+write per step: {mean:?}");
        assert!(mean < std::time::Duration::from_millis(50), "{mean:?}");
    }
}
