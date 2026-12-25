//! Root compatibility for the independently compiled Engine component owner.
#[cfg(test)]
use crate::store::StoreRootExt;
#[cfg(test)]
use crate::*;
pub(crate) use webagent_engine::components::*;
#[cfg(test)]
pub(crate) async fn pause(app: &App, run: &mut Value) -> Result<()> {
    app.engine().component_pause(run).await
}
#[cfg(test)]
pub(crate) async fn restore(app: &App, id: &str) -> Result<()> {
    app.engine().component_restore(id).await
}
#[cfg(test)]
mod lifecycle_tests {
    use super::*;
    #[tokio::test]
    /// A short component cooldown is waited out: the run continues to its model call and is
    /// never paused, so no administrator action is needed for one lost component call.
    async fn a_run_that_starts_during_a_cooldown_waits_instead_of_pausing() {
        use axum::routing::post;
        let _fence = crate::runtime_tests::COMPONENT_FAILURE_FENCE.lock().await;
        let (_root, mut app) = crate::runtime_tests::fixture().await;
        let mock = Router::new().route(
            "/responses",
            post(|| async {
                let event = json!({"type":"response.completed","response":{"status":"completed",
                    "output":[{"type":"message","role":"assistant",
                        "content":[{"type":"output_text","text":"done"}]}]}});
                (
                    [("content-type", "text/event-stream")],
                    format!("data: {event}\n\n"),
                )
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, mock).await.unwrap();
        });
        app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
        let sid = crate::runtime_tests::conversation(&app).await;
        let id = crate::runtime_tests::queued(&app, &sid).await;
        crate::runtime_tests::running(&app, &id, "cooldown").await;
        webagent_engine::components::fixture_pure_failure_for(
            &app.store.root,
            PROJECTION,
            std::time::Duration::from_millis(600),
        );
        assert!(!component_available(&app.store.root, PROJECTION));
        let started = std::time::Instant::now();
        let task = tokio::spawn({
            let app = app.clone();
            let id = id.clone();
            async move {
                crate::agent_loop::execute_run(app, id, "cooldown".into(), CancellationToken::new())
                    .await
            }
        });
        // The whole cooldown: a run waiting for it must not become a paused run.
        while started.elapsed() < std::time::Duration::from_millis(400) {
            let run = app.run(&id).await.unwrap();
            assert_ne!(
                run["status"], "paused",
                "a component cooldown paused the run: {}",
                run["error"]
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        tokio::time::timeout(Duration::from_secs(30), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let done = app.run(&id).await.unwrap();
        assert_eq!(done["status"], "completed", "{}", done["error"]);
        assert!(done["component_pause"].is_null());
        server.abort();
    }
    #[tokio::test]
    /// A component that is gone (here: disabled) still pauses a starting run at once; only a
    /// cooldown is waited out.
    async fn a_disabled_component_still_pauses_a_starting_run() {
        let _fence = crate::runtime_tests::COMPONENT_FAILURE_FENCE.lock().await;
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let id = crate::runtime_tests::queued(&app, &sid).await;
        save_controls(
            &app.store.root,
            &Controls {
                revision: 1,
                disabled: vec![PROJECTION.into()],
            },
        )
        .unwrap();
        crate::runtime_tests::running(&app, &id, "disabled").await;
        let started = std::time::Instant::now();
        crate::agent_loop::execute_run(
            app.clone(),
            id.clone(),
            "disabled".into(),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "an unusable component must pause at once, not wait out a cooldown"
        );
        let paused = app.run(&id).await.unwrap();
        assert_eq!(paused["status"], "paused");
        assert_eq!(paused["component_pause"]["component"], PROJECTION);
        assert!(retained_pause(&paused));
    }
    #[tokio::test]
    /// Restore retained component pauses only after checking current dispatch authority.
    async fn restoration_preserves_manual_pauses_and_rechecks_access() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let id = crate::runtime_tests::queued(&app, &sid).await;
        let mut run = app.run(&id).await.unwrap();
        let input = run["input"].clone();
        pause(&app, &mut run).await.unwrap();
        assert_eq!(run["status"], "paused");
        // An earlier test's component failure leaves a process-wide cooldown (seconds) during which
        // restore rightly keeps runs paused; wait it out so this checks the restore decision itself.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while !available(&app.store.root) && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        restore(&app, &id).await.unwrap();
        let restored = app.run(&id).await.unwrap();
        assert_eq!(restored["status"], "queued");
        assert_eq!(restored["input"], input);
        let mut manual = restored;
        manual["status"] = json!("paused");
        manual["component_pause"] = Value::Null;
        app.save(&mut manual).await.unwrap();
        restore(&app, &id).await.unwrap();
        assert_eq!(app.run(&id).await.unwrap()["status"], "paused");
        pause(&app, &mut manual).await.unwrap();
        manual["selection_plan"] = Value::Null;
        app.save(&mut manual).await.unwrap();
        restore(&app, &id).await.unwrap();
        assert_eq!(app.run(&id).await.unwrap()["status"], "stopped");
    }
    /// A paused run whose saved record is not a component pause is read once, until a save
    /// raises its revision; a component pause is never remembered, so it is restored once its
    /// component is back, after staying paused while the component was off.
    #[tokio::test]
    async fn restore_reads_a_manual_pause_once_and_retries_a_component_pause() {
        use webagent_engine::runtime::components::not_retained;
        let _fence = crate::runtime_tests::COMPONENT_FAILURE_FENCE.lock().await;
        let (_root, app) = crate::runtime_tests::fixture().await;
        let account = app.store.current_user_id().to_owned();
        let sid = crate::runtime_tests::conversation(&app).await;
        let id = crate::runtime_tests::queued(&app, &sid).await;
        let revision = || async { app.run(&id).await.unwrap()["run_revision"].as_u64() };
        let mut run = app.run(&id).await.unwrap();
        run["status"] = json!("paused");
        app.save(&mut run).await.unwrap();
        let first = revision().await;
        assert!(first.is_some());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while !available(&app.store.root) && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        restore(&app, &id).await.unwrap();
        assert!(not_retained::known(&account, &id, first));
        restore(&app, &id).await.unwrap();
        assert_eq!(app.run(&id).await.unwrap()["status"], "paused");
        assert_eq!(revision().await, first, "a skipped run is not written");
        // A save raises the revision, so the run is read again.
        let mut run = app.run(&id).await.unwrap();
        app.save(&mut run).await.unwrap();
        let second = revision().await;
        assert_ne!(second, first);
        assert!(!not_retained::known(&account, &id, second));
        restore(&app, &id).await.unwrap();
        assert!(not_retained::known(&account, &id, second));
        // A component pause while its component is off stays paused and is not remembered.
        let mut run = app.run(&id).await.unwrap();
        pause(&app, &mut run).await.unwrap();
        save_controls(
            &app.store.root,
            &Controls {
                revision: 1,
                disabled: vec![PROJECTION.into()],
            },
        )
        .unwrap();
        restore(&app, &id).await.unwrap();
        assert_eq!(app.run(&id).await.unwrap()["status"], "paused");
        let third = revision().await;
        assert!(!not_retained::known(&account, &id, third));
        // Back on: the next visit restores it.
        save_controls(
            &app.store.root,
            &Controls {
                revision: 2,
                disabled: vec![],
            },
        )
        .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while !available(&app.store.root) && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        restore(&app, &id).await.unwrap();
        assert_eq!(app.run(&id).await.unwrap()["status"], "queued");
    }
    /// C9: after the start-up sweep, a component pause made by this loop is restored by a sweep
    /// of the accounts it paused runs in (not of every account), as soon as the pause is seen.
    #[tokio::test]
    async fn a_component_pause_in_this_loop_is_restored_by_the_next_sweep() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let id = crate::runtime_tests::queued(&app, &sid).await;
        let status = |run: &Value| run["status"].as_str().unwrap_or("").to_owned();
        // The only run slot is held, so the restored run stays queued where the test sees it.
        let slot = app.slots.clone().acquire_owned().await.unwrap();
        let task = tokio::spawn(crate::agent_loop::scheduler(app.clone()));
        for _ in 0..3 {
            crate::wake::notify(&app).await;
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        }
        // An earlier test's component failure leaves a short process-wide cooldown.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while !available(&app.store.root) && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        let mut run = app.run(&id).await.unwrap();
        pause(&app, &mut run).await.unwrap();
        assert_eq!(status(&app.run(&id).await.unwrap()), "paused");
        crate::wake::notify(&app).await;
        let paused = std::time::Instant::now();
        while status(&app.run(&id).await.unwrap()) == "paused" {
            assert!(
                paused.elapsed() < std::time::Duration::from_secs(10),
                "the paused run was not restored by the scheduler's sweep"
            );
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        assert_eq!(status(&app.run(&id).await.unwrap()), "queued");
        drop(slot);
        app.stop.cancel();
        task.await.unwrap();
    }
    #[tokio::test]
    /// Fence ordinary and compaction dispatch when a component disappears during credential refresh.
    async fn removal_during_credentials_pauses_normal_and_system_dispatch() {
        use axum::routing::post;
        for compact in [false, true] {
            let (_root, mut app) = crate::runtime_tests::fixture().await;
            let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let captured = calls.clone();
            let mock=Router::new().route("/responses",post(move|Json(_body):Json<Value>|{
    let calls=captured.clone();async move{
     calls.fetch_add(1,Ordering::Relaxed);let event=json!({"type":"response.completed","response":{"status":"completed","output":[]}});
     ([("content-type","text/event-stream")],format!("data: {event}\n\n"))
    }
   }));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                axum::serve(listener, mock).await.unwrap();
            });
            app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
            let sid = crate::runtime_tests::conversation(&app).await;
            let id = crate::runtime_tests::queued(&app, &sid).await;
            let mut run = app.run(&id).await.unwrap();
            if compact {
                // Only Base stays on, so the sent tool schemas stay small beside the history.
                crate::runtime_tests::shrink_to_base(&app.store, "shared_default").await;
                let mut config =
                    context_compaction::Config::read(&app.compaction_config_path).unwrap();
                config.tail_tokens = 50;
                config.summary_tokens = 30;
                config.summary_reserve_bytes = 300;
                config.persist(&app.compaction_config_path).unwrap();
                // No background window: the run folds on Compaction before its model call.
                crate::runtime_tests::standard_compaction_row(
                    &app,
                    webagent_models::compaction::ModelCompaction {
                        // A 20,000 ceiling keeps 16,384 for the request; the run folds at
                        // 98% of it, below this trigger.
                        trigger_tokens: Some(16_100),
                        ceiling_tokens: Some(20_000),
                        ..Default::default()
                    },
                )
                .await;
                let mut history:Vec<Value>=(0..24).map(|index|json!({"role":if index%2==0{"user"}else{"assistant"},"content":"old".repeat(1400)})).collect();
                history.push(json!({"role":"user","content":"latest"}));
                run["input"] = Value::Array(history);
                app.save(&mut run).await.unwrap();
            }
            assert!(app
                .store
                .claim_run(&mut run, "engine-race-loop", "engine-race")
                .await
                .unwrap());
            let credentials = app.refresh.lock().await;
            let task_app = app.clone();
            let task_id = id.clone();
            let task = tokio::spawn(async move {
                crate::agent_loop::execute_run(
                    task_app,
                    task_id,
                    "engine-race".into(),
                    CancellationToken::new(),
                )
                .await
            });
            tokio::time::timeout(Duration::from_secs(20), async {
                loop {
                    let current = app.run(&id).await.unwrap();
                    if if compact {
                        current["engine_component_prepared"]["kind"] == "compaction"
                    } else {
                        !current["context_assembly_report"].is_null()
                    } {
                        break;
                    }
                    if task.is_finished() {
                        panic!("run ended before credential boundary: {}", current["error"]);
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            save_controls(
                &app.store.root,
                &Controls {
                    revision: 1,
                    disabled: vec![CONTEXT.into()],
                },
            )
            .unwrap();
            drop(credentials);
            tokio::time::timeout(Duration::from_secs(10), task)
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            let paused = app.run(&id).await.unwrap();
            assert_eq!(paused["status"], "paused");
            assert_eq!(paused["component_pause"]["component"], CONTEXT);
            assert_eq!(calls.load(Ordering::Relaxed), 0);
            server.abort();
        }
    }
    #[tokio::test]
    async fn pure_component_pauses_keep_the_specific_registered_identity() {
        let (_root, app) = Box::pin(crate::runtime_tests::fixture()).await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let id = crate::runtime_tests::queued(&app, &sid).await;
        let mut run = app.run(&id).await.unwrap();
        let input = run["input"].clone();
        save_controls(
            &app.store.root,
            &Controls {
                revision: 1,
                disabled: vec![ASSETS.into(), CAPABILITY.into(), PROJECTION.into()],
            },
        )
        .unwrap();
        for component in [ASSETS, CAPABILITY, PROJECTION] {
            run["component_pause"] = json!({"component":component,"version":1});
            pause(&app, &mut run).await.unwrap();
            assert_eq!(run["component_pause"]["component"], component);
            assert_eq!(run["input"], input);
            assert!(retained_pause(&run));
            restore(&app, &id).await.unwrap();
            assert_eq!(app.run(&id).await.unwrap()["status"], "paused");
            let mut unsafe_run = run.clone();
            unsafe_run["pending"] = json!({"state":"executing"});
            assert!(!retained_pause(&unsafe_run));
        }
    }
}
#[cfg(test)]
mod background_retry_tests {
    use super::*;
    /// A silent workload still recovers after the existing cooldown when healthy rescans are infrequent.
    #[tokio::test]
    async fn failure_cooldown_wakes_a_long_interval_without_a_hint() {
        let _fence = crate::runtime_tests::COMPONENT_FAILURE_FENCE.lock().await;
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.runtime
            .write()
            .await
            .scheduler
            .background_rescan_interval_ms = 60000;
        sqlx::query("DROP TABLE IF EXISTS background_task_index")
            .execute(&app.store.pool)
            .await
            .unwrap();
        webagent_engine::components::fixture_background_failure_for(
            webagent_engine::ports::AgentMetadata::root((&app.store)),
            Duration::from_millis(200),
        );
        let service = tokio::spawn(crate::background_tasks::service(app.clone()));
        let exists = || async {
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM sqlite_master WHERE name='background_task_index'",
            )
            .fetch_one(&app.store.pool)
            .await
            .unwrap()
                > 0
        };
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert!(!exists().await);
        tokio::time::timeout(Duration::from_secs(2), async {
            while !exists().await {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        app.stop.cancel();
        tokio::time::timeout(Duration::from_secs(1), service)
            .await
            .unwrap()
            .unwrap();
    }
}
#[cfg(test)]
mod smoke_probe {
    /// Broker linked-mode proof: this debug test binary is the linked reference, so the
    /// pipeline needs no separate debug build of the app. Runs only when selected by name.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn context_smoke_to_file() {
        let path = std::env::var_os("WEBAGENT_CONTEXT_SMOKE_OUT").expect("smoke output path");
        std::fs::write(path, format!("{}\n", super::context_smoke().await.unwrap())).unwrap();
    }

    /// Any policy the app accepts passes, at the limits of its sizes too; one it refuses fails.
    #[cfg(feature = "linked-context")]
    #[tokio::test(flavor = "multi_thread")]
    async fn context_smoke_accepts_every_valid_policy_and_no_other() {
        let shipped = serde_json::to_value(crate::context_compaction::fixed_config()).unwrap();
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("policy.json");
        let write = |changes: &[(&str, u64)]| {
            let mut policy = shipped.clone();
            for (key, value) in changes {
                policy[*key] = serde_json::json!(value);
            }
            std::fs::write(&path, policy.to_string()).unwrap();
        };
        for changes in [
            &[("summary_reserve_bytes", 81_920)][..],
            // The lowest trigger the rules allow: above a one-token tail and summary.
            &[
                ("trigger_tokens", 3),
                ("ceiling_tokens", 3),
                ("tail_tokens", 1),
                ("summary_tokens", 1),
                ("characters_per_token", 1),
            ],
            &[
                ("trigger_tokens", 10_000_000),
                ("ceiling_tokens", 10_000_000),
                ("summary_tokens", 5_000_000),
            ],
        ] {
            write(changes);
            crate::context_compaction::Config::read(&path).unwrap();
            let smoke = super::context_smoke_with(path.clone()).await;
            assert!(smoke.is_ok(), "{changes:?}: {smoke:?}");
        }
        // One byte past the allowed reserve, a file that is not JSON, and no file.
        write(&[("summary_reserve_bytes", 81_921)]);
        assert!(super::context_smoke_with(path.clone()).await.is_err());
        std::fs::write(&path, "{").unwrap();
        assert!(super::context_smoke_with(path.clone()).await.is_err());
        std::fs::remove_file(&path).unwrap();
        assert!(super::context_smoke_with(path).await.is_err());
    }
}
