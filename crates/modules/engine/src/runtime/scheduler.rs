//! Engine-owned dispatcher claims, leases, startup recovery and fail-stop supervision.
use super::{config, models::ModelRecords, ports::*, watchdog, Runtime};
use crate::context::abilities::Catalog;
use crate::context::memory;
use crate::ports::*;
use crate::{now, status, uuid};
use anyhow::Result;
use serde_json::{json, Value};
use std::{sync::atomic::Ordering, time::Duration};
impl<
        S: ScopedStorage
            + ModelRecords
            + ToolJournal
            + SessionRecords
            + ChatEffects
            + AdmissionEffects
            + NotificationEffects
            + UsageEffects
            + RunObservation
            + RunPresentation,
        C: config::SchemaCatalog,
        B: Catalog,
        A: super::actions::Actions<S> + Clone + PartialEq,
        H: ChatAuthority<S>,
        M: ModuleBindings<S>,
        X: AgentPolicy<S>
            + NativePolicy
            + CredentialBindings<S>
            + SkillSources<S>
            + PromptSlots<S>
            + MainGuidance<S>
            + ModelDiagnostics<S>
            + InstallationAccess<S>
            + ContextDiagnostics<S>
            + ProviderUsage
            + StartupPolicy<S>
            + FollowupQueue<S>
            + PublicationObservation<S, B>
            + super::native::NativeDispatch<S, C, B, H::Binding>,
    > Runtime<S, C, B, A, H, M, X>
{
    //! Claim queued runs and renew their leases while the loop is alive.

    // A frozen Auto release can inherit runs paused by the previous approval policy.
    // Only an undispatched tool is requeued; the claimed run checks live Deny again.
    /// Returns when the wait expires (`u64::MAX`: never) for a run that was waiting, so the
    /// pass can store the account's earliest expiry; `None` for a run that was not waiting.
    /// P1: whether the account opened as `user_app` has anything for this pass's own-work
    /// steps, from a fresh plain read made on every pass (nothing is kept): a queued, paused,
    /// parked or approval-waiting run, an unacknowledged loop command, a queued message, a
    /// follow-up ledger or staged notice, or an approval expiry this process has not yet
    /// stored as cleared. A failed read counts as work, so the account is visited as before.
    /// dispatch_work release 2: with `scheduler.dispatch_work_source` = `table`, a row due in
    /// the account's `dispatch_work` table decides instead; a missing table or trigger, or a
    /// failed table read, falls back to the plain read (never "no work"). Returns (visit,
    /// decided by the table). Only whether to look: everything a visit does is read fresh.
    async fn account_has_work(user_app: &Self, source: config::DispatchWorkSource) -> (bool, bool) {
        let account = crate::ports::Records::current_user_id(user_app.store.records());
        let settled = expiry_settled(&APPROVAL_EXPIRIES, account);
        if !settled {
            return (true, false);
        }
        if source == config::DispatchWorkSource::Table {
            let read = crate::send_future(webagent_storage::dispatch_work::due(
                ScopedStorage::user_pool(user_app.store.records()),
                i64::try_from(now()).unwrap_or(i64::MAX),
            ))
            .await;
            if let Some(due) = table_verdict(read) {
                return (due, true);
            }
        }
        let read = match crate::send_future(user_app.store.scheduler_has_work()).await {
            Ok(false) => crate::send_future(user_app.store.dispatch_work_pending()).await,
            other => other,
        };
        if let Err(error) = &read {
            tracing::debug!(%error, "Dispatch work read failed; the account is visited");
        }
        (visit_account(settled, &read), false)
    }

    pub async fn requeue_auto_approval(app: &Self, id: &str) -> Result<Option<u64>> {
        if app.active.lock().await.contains_key(id) {
            return Ok(None);
        }
        let run = app.run(id).await?;
        if status(&run) != "waiting_approval" {
            return Ok(None);
        }
        let expiry = config::Config::<C>::read(&app.runtime_path)?
            .tools
            .approval_expiry_seconds;
        let expires_at = if expiry > 0 && run["pending"]["decision"].is_null() {
            run["pending"]["waiting_since"]
                .as_u64()
                .map_or(u64::MAX, |since| since.saturating_add(expiry))
        } else {
            u64::MAX
        };
        // A run this pass requeues or stops was written, so the account is evaluated again
        // and the next pass recomputes its expiry; reporting the old one only visits early.
        Self::requeue_waiting(app, run, expiry)
            .await
            .map(|()| Some(expires_at))
    }
    async fn requeue_waiting(app: &Self, mut run: Value, expiry: u64) -> Result<()> {
        let sid = run["session_id"].as_str().unwrap_or("").to_owned();
        // An outside agent's run never parks: it waits for the result of this very run, so a
        // message the person types meanwhile stays queued until the approval is decided.
        if run["parked"] != true && run["outside"].is_null() && app.steer_waiting(&run).await? {
            return app.park_approval(run).await;
        }
        if run["parked"] == true && app.parked_call_cancelled(&run).await? {
            run["pending"]["decision"] = json!("deny");
            run["status"] = json!("queued");
            // Admission-lock R6: the slot first (a parked run's was set aside), then the run as
            // going. A failure leaves it parked; the account's next visit tries again.
            crate::send_future(crate::ports::AdmissionEffects::retake_requester_slot(
                app.store.records(),
                &run,
            ))
            .await?;
            return app.save(&mut run).await;
        }
        // An approval left undecided past the configured expiry counts as declined; the
        // run continues and the agent is told not to retry.
        if expiry > 0
            && run["pending"]["decision"].is_null()
            && run["pending"]["waiting_since"]
                .as_u64()
                .is_some_and(|since| crate::now() >= since.saturating_add(expiry))
        {
            run["pending"]["decision"] = json!("deny");
            run["pending"]["expired"] = json!(true);
            run["status"] = json!("queued");
            // Admission-lock R6: as above (a no-op when the run still holds its slot).
            crate::send_future(crate::ports::AdmissionEffects::retake_requester_slot(
                app.store.records(),
                &run,
            ))
            .await?;
            let public = app.store.records().present_run(&run);
            return app
                .store
                .save_run_observed(&mut run, "run_status", &public)
                .await;
        }
        let mut restricted = Vec::new();
        fn requires_specific_approval(pending: &Value) -> bool {
            !pending["authorization"].is_null()
                || crate::tools::retry_guard::needs_specific_approval(pending)
        }
        if requires_specific_approval(&run["pending"]) {
            restricted.push(run["pending"].clone());
        }
        if let Some(batch) = run["batch"].as_array() {
            restricted.extend(
                batch
                    .iter()
                    .map(|item| item["pending"].clone())
                    .filter(requires_specific_approval),
            );
        }
        if !restricted.is_empty() {
            let requester = run["requester_user_id"]
                .as_str()
                .unwrap_or(app.store.current_user_id());
            let agent = run["agent_id"].as_str().unwrap_or("shared_default");
            let access = app
                .chat
                .live_access(app.store.records(), requester, &sid, agent)
                .await;
            // An unreadable answer is no refusal (#605): the card waits for the next pass.
            let access = match access {
                Err(error) if super::access_unreadable(&error) => return Err(error),
                access => access,
            };
            let mut actor_app = app.clone();
            actor_app.chat_actor = Some(requester.to_owned());
            // A modes or Main Chat error still invalidates the waiting call, as when
            // `ability_controls` read the full mode (statement reduction S2 item 3).
            let controls = async {
                let controls = actor_app.ability_controls_for(&sid, requester).await?;
                actor_app.session_mode_for(&sid, requester).await?;
                anyhow::Ok(controls)
            }
            .await;
            let controls = match controls {
                Err(error) if super::access_unreadable(&error) => return Err(error),
                controls => controls,
            };
            let mut invalid = !app.chat.run_chat_exists(app.store.records(), &run).await?
                || !app.run_model_grant(&run).await?
                || access.as_ref().map_or(true, |access| !access.admitted());
            for pending in restricted {
                // A settings change leaves a critical or repeat-confirmation card open: when it
                // is approved, dispatch decides the call against the current settings
                // (docs/tool-policy.md). Only a credential owner's authorization is bound to
                // the settings it was requested under.
                let owner_authorization = !pending["authorization"].is_null();
                let revisions_valid = !owner_authorization
                    || match (&controls, &access) {
                        (Ok((mode, visibility, state)), Ok(access)) => {
                            pending["mode_revision"].as_u64().unwrap_or(0) == *mode
                                && pending["visibility_revision"] == visibility["revision"]
                                && pending["ability_state_revision"] == state["revision"]
                                && pending["access_revision"] == json!(access.revision)
                        }
                        _ => false,
                    };
                if !revisions_valid
                    || !app
                        .native
                        .valid(app.store.records(), &run, &pending)
                        .await?
                {
                    invalid = true;
                    break;
                }
            }
            if invalid {
                fn cancel(pending: &mut Value) {
                    if matches!(pending["state"].as_str(), Some("waiting" | "requested")) {
                        pending["state"] = json!("cancelled");
                        pending["decision"] = Value::Null;
                        pending["human_approved"] = json!(false);
                    }
                }
                cancel(&mut run["pending"]);
                if let Some(batch) = run["batch"].as_array_mut() {
                    for item in batch {
                        cancel(&mut item["pending"]);
                    }
                }
                run["status"] = json!("stopped");
                run["error"] =
                    json!("Specific action authorization changed; request a fresh action");
                app.save(&mut run).await?;
            }
            // Credential ownership and an additional matching intent always require
            // their specific human approval; Auto must not rewrite its stable ID.
            return Ok(());
        }
        if status(&run) != "waiting_approval"
            || run["pending"]["state"] != "waiting"
            || !app
                .session_mode_for(
                    &sid,
                    run["requester_user_id"]
                        .as_str()
                        .unwrap_or(app.store.current_user_id()),
                )
                .await
                .is_ok_and(|mode| mode["execution_mode"] == "auto")
        {
            return Ok(());
        }
        run["pending"]["id"] = json!(uuid());
        run["pending"]["state"] = json!("requested");
        run["pending"]["decision"] = Value::Null;
        run["status"] = json!("queued");
        app.save(&mut run).await
    }
    /// Offer paused runs to `component_restore`: every account's when `every` (the start-up
    /// sweep), else only the accounts this process paused a run in since the last sweep
    /// (C9: a component outage under load opened all accounts under the dispatch gate). An
    /// account whose read failed or that still holds a paused run (one running in this loop
    /// just now) is noted again for the next sweep. True when every account was read; a
    /// failure leaves the sweep pending for the next pass. Called without the loop's lock:
    /// each account is opened first and then holds the lock for its restores
    /// ([`super::recovery::open_then_lock`]), so a full account-database pool never stops the
    /// other runs' steps; an account that could not be opened is noted for the next sweep.
    async fn restore_sweep(app: &Self, every: bool) -> bool {
        let users = if every {
            let Ok(users) = crate::send_future(app.user_ids(true)).await else {
                return false;
            };
            users
        } else {
            super::components::take_paused(&app.control_dir)
        };
        let mut complete = true;
        for user in users {
            let restored = crate::send_future(async {
                let (view, _guard) =
                    super::recovery::open_then_lock(app.for_user_view(&user), &app.handles.gate)
                        .await;
                let view = view.ok()?;
                let runs = view.store.scheduler_runs().await.ok()?;
                let mut done = true;
                let mut paused = false;
                for (id, state) in runs {
                    if state != "paused" {
                        continue;
                    }
                    paused = true;
                    if view.component_restore(&id).await.is_err() {
                        tracing::warn!("Engine component restoration deferred");
                        done = false;
                    }
                }
                let left = paused
                    && view
                        .store
                        .scheduler_runs()
                        .await
                        .ok()?
                        .iter()
                        .any(|(_, state)| state == "paused");
                Some((done, left))
            })
            .await;
            match restored {
                Some((true, false)) => {}
                Some((done, _)) => {
                    complete &= done;
                    super::components::note_paused(&app.control_dir, &user);
                }
                None => {
                    complete = false;
                    super::components::note_paused(&app.control_dir, &user);
                }
            }
        }
        complete
    }
    /// The accounts the clean-up worker visits now: every one when `visited` is a day old or
    /// more (then set to `now`), else those with work. The periodic scan skips idle accounts,
    /// whose old rows and long-deleted chats are due by time alone.
    pub async fn cleanup_user_ids(
        &self,
        visited: &mut Option<std::time::Instant>,
        now: std::time::Instant,
    ) -> Result<Vec<String>> {
        const EVERY_ACCOUNT: Duration = Duration::from_secs(86_400);
        let every = visited.is_none_or(|at| now.saturating_duration_since(at) >= EVERY_ACCOUNT);
        let users = self.user_ids(every).await?;
        if every {
            *visited = Some(now);
        }
        Ok(users)
    }
    // Retire compacted reasoning outside the run loop. Each user-store job commits
    // atomically and remains queued after a failed attempt or process restart.
    async fn reasoning_cleanup_worker(app: Self) {
        let mut visited = None;
        loop {
            if app.stop.is_cancelled() {
                break;
            }
            let now = std::time::Instant::now();
            match crate::send_future(app.cleanup_user_ids(&mut visited, now)).await {
                Ok(users) => {
                    for user in users {
                        if app.stop.is_cancelled() {
                            break;
                        }
                        // One account at a time (see `user_ids`).
                        let Ok(user) = app.for_user_view(&user).await else {
                            continue;
                        };
                        if let Err(error) = user.store.cleanup_one_reasoning().await {
                            tracing::warn!("Reasoning cleanup deferred: {error}");
                        }
                    }
                }
                Err(error) => tracing::warn!("Reasoning cleanup user scan deferred: {error}"),
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    }
    // This is the loop container's dispatcher: announce that it is alive, notice
    // queued work, claim a lease, and start at most the configured number of runs.
    #[cfg(test)]
    pub async fn scheduler(app: Self) {
        Self::scheduler_with_progress(app, watchdog::Progress::new()).await;
    }

    pub fn scheduler_with_progress(
        app: Self,
        progress: watchdog::Progress,
    ) -> impl std::future::Future<Output = ()> + Send {
        async move {
            use watchdog::Stage;
            let wake_listener =
                crate::send_future(crate::wake::listener(&app.control_dir, app.stop.clone()))
                    .await
                    .ok();
            let naming_app = app.clone();
            let naming = tokio::spawn(async move {
                crate::send_future(naming_app.native.naming_service(naming_app.native_view())).await
            });
            let cleanup = tokio::spawn(Self::reasoning_cleanup_worker(app.clone()));
            let manager_app = app.clone();
            let manager = tokio::spawn(async move {
                crate::send_future(
                    manager_app
                        .native
                        .manager_service(manager_app.native_view()),
                )
                .await
            });
            let modules_app = app.clone();
            let modules = tokio::spawn(async move {
                crate::send_future(
                    modules_app
                        .native
                        .modules_service(modules_app.native_view()),
                )
                .await
            });
            let background = tokio::spawn(app.clone().background_service());
            let keep_alive = tokio::spawn(app.clone().keep_alive_service());
            let model_health = tokio::spawn(app.clone().model_health_service());
            // The loop process's owner id, admitted by the member fence at start (a fresh one
            // when the scheduler runs without it, as in tests).
            let owner = crate::partition::member_owner().unwrap_or_else(uuid);
            // LOOP-WRITER: a loop process (admitted by the member fence) hands its usage-ledger
            // writes to one shared-database writer on its own connection instead of making
            // them inside the dispatch gate; without the fence (tests) they stay direct.
            let writer = if crate::partition::member_owner().is_some() {
                let settings = crate::send_future(app.runtime.read())
                    .await
                    .scheduler
                    .writer();
                crate::usage_writer::start(
                    ScopedStorage::application_pool(app.store.records()),
                    settings,
                )
            } else {
                None
            };
            // LOOP-WRITER R2: the writer runs the requester-slot reconcile a finished run asks
            // for, outside the loop's lock. The reconcile covers every changed account under
            // the state root, so this process's own store serves for all of them.
            if let Some(writer) = &writer {
                let store = app.store.records().clone();
                writer.set_reconcile(crate::usage_writer::action(move || {
                    let store = store.clone();
                    async move {
                        crate::send_future(AdmissionEffects::reconcile_requester_slots(&store))
                            .await
                    }
                }));
            }
            let heartbeat_app = app.clone();
            let heartbeat_owner = owner.clone();
            let member = crate::partition::own().unwrap_or_default();
            let heartbeat = tokio::spawn(webagent_issue_reporting::system::system_task(
                async move {
                    let mut last_beat = tokio::time::Instant::now();
                    loop {
                        if heartbeat_app.stop.is_cancelled() {
                            break;
                        }
                        match crate::send_future(heartbeat_app.store.beat_loop_member(
                            member,
                            &heartbeat_owner,
                            crate::partition::MemberState::Serving,
                        ))
                        .await
                        {
                            Ok(true) => last_beat = tokio::time::Instant::now(),
                            // A loop started with another count is alive: stop serving at once so
                            // no account is served by two loops; the supervisor restarts this one
                            // and the fence holds it until the count agrees.
                            Ok(false) => {
                                tracing::error!(
                                    index = member.index,
                                    loops = member.loops,
                                    "A live loop runs with a different loop count; stopping"
                                );
                                heartbeat_app.stop.cancel();
                                break;
                            }
                            // This loop still counts as live; the next beat comes in two seconds.
                            Err(error) if beat_in_time(last_beat.elapsed()) => {
                                tracing::warn!("Loop heartbeat late: {error}");
                            }
                            Err(error) => tracing::error!("Loop heartbeat failed: {error}"),
                        }
                        tokio::select! {_=heartbeat_app.stop.cancelled()=>break,_=tokio::time::sleep(Duration::from_secs(2))=>{}}
                    }
                },
            ));
            let mut last_recovery = 0;
            // Component-paused runs are not work the scan returns: every account is swept once
            // at start; after a component pause in this loop, and when components come back or
            // shutoff ends after the loop saw them away, the accounts this loop paused runs in
            // are swept (C9).
            let mut restore_sweep = true;
            // C9: only the first sweep of this process reads every account.
            let mut full_sweep = true;
            let mut seen_pauses = super::components::COMPONENT_PAUSES.load(Ordering::Acquire);
            // The requester whose run the loop started last; the next pass starts after it.
            let mut last_served: Option<String> = None;
            // C7: each account's own work as the last full pass left it (see `OwnWork`).
            let mut own_work: std::collections::HashMap<String, OwnWork<Self>> =
                std::collections::HashMap::new();
            // P1 fallback: when each account's last full visit in this process was (only the
            // time; see `fallback_due`).
            let mut full_visits: std::collections::HashMap<String, std::time::Instant> =
                std::collections::HashMap::new();
            // dispatch_work release 1: when each account last logged a table disagreement
            // (at most one warning per account per minute).
            let mut table_warned: std::collections::HashMap<String, std::time::Instant> =
                std::collections::HashMap::new();
            loop {
                if app.stop.is_cancelled() {
                    break;
                }
                // A drain (SIGTERM cleared `ready`) dispatches and recovers nothing, but this
                // loop stays alive so heartbeats and running runs' lease watchers keep going.
                if !app.ready.load(Ordering::Acquire) {
                    progress.at(Stage::Idle);
                    crate::send_future(crate::wake::wait(1000, &app.stop)).await;
                    continue;
                }
                // Adopt scheduler and cache limits without replacing active runs.
                match config::Config::<C>::read(&app.runtime_path) {
                    Ok(config) => {
                        let mut previous = crate::send_future(app.runtime.write()).await;
                        if previous.cache.context_budget_bytes != config.cache.context_budget_bytes
                        {
                            app.store.configure_cache(config.cache.context_budget_bytes);
                        }
                        let background_changed = previous.scheduler.background_rescan_interval_ms
                            != config.scheduler.background_rescan_interval_ms;
                        *previous = config;
                        super::shadow_sampling::SAMPLER.configure(
                            &previous.revision_shadow,
                            previous.scheduler.max_active_runs,
                            previous.scheduler.loops,
                        );
                        super::held_write::configure(previous.diagnostics.held_write_warn_ms);
                        super::dispatch_timing::configure(
                            previous.diagnostics.dispatch_wait_warn_ms,
                        );
                        if let Some(writer) = &writer {
                            writer.writer().configure(previous.scheduler.writer());
                        }
                        drop(previous);
                        if background_changed {
                            crate::send_future(crate::wake::notify(&app.control_dir)).await;
                        }
                    }
                    Err(_) => {
                        tracing::error!("Live runtime configuration rejected");
                        crate::send_future(tokio::time::sleep(Duration::from_secs(1))).await;
                        continue;
                    }
                }
                // Sampling can end while idle (its hold runs out): evaluate it here, and write
                // this loop's sampling state when it changed (otherwise once a minute).
                super::shadow_sampling::SAMPLER.refresh(super::shadow_sampling::now_ms());
                crate::send_future(super::revision_shadow::flush(
                    ScopedStorage::application_pool(app.store.records()),
                ))
                .await;
                app.native
                    .record_source_adoption(app.store.records(), &app.abilities);
                let _ = crate::components::adoption(
                    crate::ports::AgentMetadata::root(app.store.records()),
                    "loop",
                );
                // The heartbeat task above is the one writer of the loop heartbeat (every 2 s);
                // a stuck pass shows in the watchdog's stage progress instead.
                progress.at(Stage::Heartbeat);
                if now() - last_recovery
                    >= crate::send_future(app.runtime.read())
                        .await
                        .scheduler
                        .recovery_interval_ms
                        .div_ceil(1000)
                {
                    progress.at(Stage::Recovery);
                    if crate::send_future(Self::recover_with(&app, false, Some(&progress)))
                        .await
                        .is_err()
                    {
                        tracing::error!("Recovery scan failed");
                    }
                    last_recovery = now();
                }
                progress.at(Stage::DispatchGate);
                let _guard = crate::send_future(app.handles.gate.lock()).await;
                let mut sweep_now = false;
                let shutoff = crate::send_future(app.shutoff()).await;
                let pauses = super::components::COMPONENT_PAUSES.load(Ordering::Acquire);
                if pauses != seen_pauses {
                    seen_pauses = pauses;
                    restore_sweep = true;
                }
                if !matches!(shutoff, Ok(false))
                    || !crate::components::available(crate::ports::AgentMetadata::root(
                        app.store.records(),
                    ))
                {
                    restore_sweep = true;
                } else {
                    sweep_now = restore_sweep;
                }
                // The account scan, the restore sweep and the passes over idle accounts no longer
                // hold the loop's process-wide lock; each account's restores, commands,
                // follow-ups, approvals and claims run under it, taken after the account is
                // open (LOOP-GATE-SLOT), so no account is handled half-locked and no wait for an
                // account-database slot holds it.
                drop(_guard);
                if sweep_now {
                    progress.at(Stage::UserScan);
                    let complete = crate::send_future(Self::restore_sweep(&app, full_sweep)).await;
                    full_sweep &= !complete;
                    restore_sweep = !complete;
                }
                if let Ok(false) = shutoff {
                    progress.at(Stage::UserScan);
                    let users = match crate::send_future(app.user_ids(false)).await {
                        Ok(users) => users,
                        Err(error) => {
                            tracing::error!("User queue scan failed: {}", error);
                            Vec::new()
                        }
                    };
                    // Queued runs of every account, claimed after all accounts' own work. Each
                    // account is opened in turn and let go (only queued runs keep a view).
                    let mut candidates = Vec::new();
                    // C7: an account unchanged since its last full pass less than `OWN_WORK`
                    // ago offers its remembered queued runs without being opened; a run its
                    // last claim refused waits for a run to end (a slot release) instead of
                    // being tried on every pass. Component trouble or shutoff forgets all.
                    // A queued reconcile (R2) frees a finished run's requester slot after the run
                    // ended; refused claims are tried again once it has run, too.
                    let releases = RELEASES
                        .load(Ordering::Acquire)
                        .wrapping_add(crate::wake::slots_freed())
                        .wrapping_add(crate::usage_writer::reconciled());
                    if restore_sweep {
                        own_work.clear();
                    }
                    own_work.retain(|user, _| users.contains(user));
                    full_visits.retain(|user, _| users.contains(user));
                    table_warned.retain(|user, _| users.contains(user));
                    let (idle_full_visit, table_compare, source) = {
                        let runtime = crate::send_future(app.runtime.read()).await;
                        (
                            Duration::from_secs(runtime.scheduler.idle_full_visit_seconds),
                            runtime.scheduler.dispatch_work_compare,
                            runtime.scheduler.dispatch_work_source,
                        )
                    };
                    let source = visit_source(source, idle_full_visit);
                    for user in users {
                        let mark = app.store.contents_mark(&user);
                        if let Some(known) = own_work.get(&user).filter(|known| known.fresh(mark)) {
                            for queued in &known.queued {
                                if known.refused.get(&queued.id) != Some(&releases) {
                                    candidates.push((
                                        queued.requester.clone(),
                                        (
                                            queued.view.clone(),
                                            queued.id.clone(),
                                            queued.run.clone(),
                                        ),
                                    ));
                                }
                            }
                            continue;
                        }
                        own_work.remove(&user);
                        let user_app = match crate::send_future(app.for_user_view(&user)).await {
                            Ok(view) => view,
                            Err(error) => {
                                tracing::warn!(%error, "Account skipped: its storage could not be opened");
                                continue;
                            }
                        };
                        // Taken after opening and before reading: a write meanwhile moves it.
                        let mark = app.store.contents_mark(&user);
                        // DISPATCH-TIMING: each awaited step warns while it waits too long.
                        let mut pass = super::dispatch_timing::Pass::start();
                        // P1: an account with nothing for the steps below is not gated and
                        // offers no candidates; it is remembered as a complete pass that found
                        // nothing queued, exactly as the full visit would have left it.
                        progress.at(Stage::RunScan);
                        let (has_work, by_table) =
                            crate::send_future(super::dispatch_timing::watch(
                                "dispatch_work",
                                &user,
                                Self::account_has_work(&user_app, source),
                            ))
                            .await;
                        pass.mark("dispatch_work");
                        // dispatch_work release 1: compare the plain read with the table, per
                        // kind. Counted only, whichever source decided the visit above.
                        // Runs before the account gate is taken (visited and skipped accounts
                        // alike); `scheduler.dispatch_work_compare` false skips the read.
                        let table_followup = if !table_compare {
                            true
                        } else {
                            match crate::send_future(webagent_storage::dispatch_work::compare(
                                ScopedStorage::user_pool(user_app.store.records()),
                                i64::try_from(now()).unwrap_or(i64::MAX),
                            ))
                            .await
                            {
                                Ok(kinds) => {
                                    note_table_compare(&mut table_warned, &user, &kinds);
                                    kinds[4].1
                                }
                                Err(error) => {
                                    TABLE_COMPARE_ERRORS.fetch_add(1, Ordering::Relaxed);
                                    tracing::debug!(%error, "dispatch_work comparison read failed");
                                    true
                                }
                            }
                        };
                        pass.mark("dispatch_table");
                        // With the cross-check on (tests), an account found idle is still
                        // walked in full and the walk's findings are compared below.
                        let cross_check = DISPATCH_CROSS_CHECK.load(Ordering::Relaxed);
                        // An idle account whose last full visit is older than
                        // `scheduler.idle_full_visit_seconds` is visited in full anyway, and
                        // what that visit finds is compared with the read below.
                        let fallback = !has_work
                            && fallback_due(
                                &mut full_visits,
                                &user,
                                idle_full_visit,
                                std::time::Instant::now(),
                            );
                        let checked_idle = !has_work && (cross_check || fallback);
                        if !has_work && !checked_idle {
                            pass.finish(&user);
                            if mark.is_some() {
                                own_work.insert(
                                    user,
                                    OwnWork {
                                        mark,
                                        at: std::time::Instant::now(),
                                        queued: Vec::new(),
                                        refused: std::collections::HashMap::new(),
                                    },
                                );
                            }
                            continue;
                        }
                        full_visits.insert(user.clone(), std::time::Instant::now());
                        if fallback {
                            FALLBACK_VISITS.fetch_add(1, Ordering::Relaxed);
                        }
                        let mut queued_here = Vec::new();
                        let mut complete = true;
                        progress.at(Stage::DispatchGate);
                        let _account_gate = crate::send_future(super::dispatch_timing::watch(
                            "account_gate",
                            &user,
                            app.handles.gate.lock(),
                        ))
                        .await;
                        pass.mark("account_gate");
                        progress.at(Stage::Commands);
                        let acknowledged = match crate::send_future(super::dispatch_timing::watch(
                            "acknowledge_loop_commands",
                            &user,
                            user_app.store.acknowledge_loop_commands(),
                        ))
                        .await
                        {
                            Ok(acknowledged) => acknowledged,
                            Err(error) => {
                                tracing::error!("Loop command validation failed: {error}");
                                continue;
                            }
                        };
                        pass.mark("acknowledge_loop_commands");
                        let (notices_found, ledgers_found) = match crate::send_future(
                            super::dispatch_timing::watch(
                                "followup_tick",
                                &user,
                                user_app.native.followup_tick(user_app.native_view()),
                            ),
                        )
                        .await
                        {
                            Ok(found) => found,
                            Err(error) => {
                                complete = false;
                                tracing::warn!("Followup queue reconciliation deferred: {error}");
                                (true, false)
                            }
                        };
                        let followups_found = notices_found || ledgers_found;
                        // A ledger with work the table had no row for (or written since).
                        if ledgers_found && !table_followup {
                            note_table_miss(&mut table_warned, &user, 4);
                        }
                        pass.mark("followup_tick");
                        let messages_found =
                            match crate::send_future(super::dispatch_timing::watch(
                                "drain_message_queues",
                                &user,
                                user_app.store.drain_message_queues(),
                            ))
                            .await
                            {
                                Ok(found) => found,
                                Err(error) => {
                                    complete = false;
                                    tracing::warn!("Message queue drain deferred: {error}");
                                    true
                                }
                            };
                        pass.mark("drain_message_queues");
                        progress.at(Stage::RunScan);
                        // The plain run index (no window, no decrypt) names the runs to act on.
                        let runs = crate::send_future(super::dispatch_timing::watch(
                            "scheduler_runs",
                            &user,
                            user_app.store.scheduler_runs(),
                        ))
                        .await;
                        pass.mark("scheduler_runs");
                        pass.finish(&user);
                        if checked_idle || cross_check {
                            let found = found_kinds(
                                acknowledged > 0,
                                followups_found,
                                messages_found,
                                runs.as_ref().map_or(true, |r| !r.is_empty()),
                            );
                            if fallback && !found.is_empty() {
                                note_fallback_miss(&user, &found, by_table);
                            }
                            if cross_check {
                                note_cross_check(
                                    user_app.store.records(),
                                    has_work,
                                    !found.is_empty(),
                                );
                            }
                        }
                        complete &= runs.is_ok();
                        if let Ok(runs) = runs {
                            // The account's earliest approval expiry, stored after the pass
                            // so an account with only approval waits rests until then.
                            let mut expires: Option<u64> = None;
                            let mut expiry_known = true;
                            let paused: std::collections::HashSet<&str> = runs
                                .iter()
                                .filter(|(_, state)| state == "paused")
                                .map(|(id, _)| id.as_str())
                                .collect();
                            super::components::not_retained::retain(&user, &paused);
                            let restore_started = std::time::Instant::now();
                            for (id, state) in runs.iter().cloned() {
                                if state == "paused" {
                                    if let Err(_) =
                                        crate::send_future(user_app.component_restore(&id)).await
                                    {
                                        complete = false;
                                        tracing::warn!("Engine component restoration deferred");
                                    }
                                    continue;
                                }
                                if state == "waiting_approval" {
                                    match crate::send_future(Self::requeue_auto_approval(
                                        &user_app, &id,
                                    ))
                                    .await
                                    {
                                        Ok(Some(at)) => {
                                            expires = Some(expires.map_or(at, |e| e.min(at)));
                                        }
                                        Ok(None) => {}
                                        Err(error) => {
                                            expiry_known = false;
                                            tracing::warn!(run_id=%id,"Auto approval reconciliation deferred: {error}");
                                        }
                                    }
                                    continue;
                                }
                                if state != "queued" {
                                    continue;
                                }
                                if !crate::components::usable(crate::ports::AgentMetadata::root(
                                    user_app.store.records(),
                                )) {
                                    complete = false;
                                    if let Ok(mut run) = crate::send_future(user_app.run(&id)).await
                                    {
                                        let _ =
                                            crate::send_future(user_app.component_pause(&mut run))
                                                .await;
                                    }
                                    continue;
                                }
                                let mut run = match crate::send_future(user_app.run(&id)).await {
                                    Ok(r) => r,
                                    Err(_) => {
                                        complete = false;
                                        continue;
                                    }
                                };
                                // A full account starts no new run: it stays queued with a note
                                // and starts once space frees; runs already going finish.
                                if run["calls"].as_array().is_none_or(Vec::is_empty)
                                    && run["call_index"].as_u64().unwrap_or(0) == 0
                                {
                                    let full = crate::send_future(user_app.store.storage_full())
                                        .await
                                        .unwrap_or(false);
                                    if hold_for_storage(&mut run, full)
                                        && crate::send_future(user_app.save(&mut run))
                                            .await
                                            .is_err()
                                    {
                                        tracing::warn!(run_id=%id, "Storage-full note deferred");
                                    }
                                    if full {
                                        complete = false;
                                        continue;
                                    }
                                }
                                let requester = run["requester_user_id"]
                                    .as_str()
                                    .unwrap_or(user_app.store.current_user_id())
                                    .to_owned();
                                queued_here.push(Queued {
                                    requester: requester.clone(),
                                    view: user_app.clone(),
                                    id: id.clone(),
                                    run: run.clone(),
                                });
                                candidates.push((requester, (user_app.clone(), id, run)));
                            }
                            // Not in the dispatch pass timing above (it ended at the run scan).
                            let restore_ms = restore_started.elapsed().as_millis();
                            if restore_ms >= 100 {
                                tracing::info!(account = %user, paused = paused.len(), restore_ms, "Loop paused-run pass");
                            }
                            // A failed reconciliation leaves the expiry due now: the account
                            // stays visited and the next complete pass stores the real one.
                            let expires = if expiry_known { expires } else { Some(0) };
                            let pool =
                                ScopedStorage::application_pool(user_app.store.records()).clone();
                            let account =
                                crate::ports::Records::current_user_id(user_app.store.records())
                                    .to_owned();
                            // LOOP-WRITER R2: a changed due row is queued for the shared-database
                            // writer instead of written under the account's lock; written
                            // directly when no writer runs.
                            let queued = if APPROVAL_EXPIRIES.is_current(
                                &account,
                                crate::due::APPROVAL,
                                expires,
                            ) {
                                true
                            } else {
                                let (due_pool, due_account) = (pool.clone(), account.clone());
                                let action = crate::usage_writer::action(move || {
                                    let (pool, account) = (due_pool.clone(), due_account.clone());
                                    async move {
                                        APPROVAL_EXPIRIES
                                            .set(&pool, &account, crate::due::APPROVAL, expires)
                                            .await
                                    }
                                });
                                crate::send_future(crate::usage_writer::submit(
                                    &pool,
                                    crate::usage_writer::Record::Action("approval_expiry", action),
                                ))
                                .await
                                .is_ok()
                            };
                            if !queued {
                                if let Err(error) = crate::send_future(APPROVAL_EXPIRIES.set(
                                    &pool,
                                    &account,
                                    crate::due::APPROVAL,
                                    expires,
                                ))
                                .await
                                {
                                    complete = false;
                                    tracing::warn!("Approval expiry not stored: {error}");
                                }
                            }
                        }
                        // Only a pass that finished every step is remembered; a deferred step
                        // is tried again on the next pass.
                        if complete && mark.is_some() {
                            own_work.insert(
                                user,
                                OwnWork {
                                    mark,
                                    at: std::time::Instant::now(),
                                    queued: queued_here,
                                    refused: std::collections::HashMap::new(),
                                },
                            );
                        }
                    }
                    // C5 fair admission: queued runs start in turn over requesters, starting
                    // after the one served last, not in account order. Admission decides each
                    // claim in its writer transaction (requester limit, per-agent cap, the
                    // server's ceiling over every loop, slots kept for administrators); this
                    // loop's own runs reaching the ceiling still stop the pass.
                    let mut waiting = std::collections::HashSet::new();
                    // QUEUE-LEVELS: runs are served by the level of their agent owner's plan
                    // (Administrator, Plus, Free, guest-owned; a run past its longest wait
                    // moves up to Plus's), each level in turn over requesters.
                    let levels = match candidates.first() {
                        Some((_, (user_app, _, _))) => {
                            let ids: Vec<&str> = candidates
                                .iter()
                                .map(|(_, (_, id, _))| id.as_str())
                                .collect();
                            crate::send_future(queue_levels(
                                ScopedStorage::application_pool(user_app.store.records()),
                                &ids,
                            ))
                            .await
                        }
                        None => std::collections::HashMap::new(),
                    };
                    let ordered = level_order(
                        candidates,
                        |(_, id, _)| levels.get(id).copied(),
                        last_served.as_deref(),
                    );
                    for (requester_key, (user_app, id, mut run)) in ordered {
                        if waiting.contains(&requester_key) {
                            continue;
                        }
                        progress.at(Stage::DispatchGate);
                        let _claim_gate = crate::send_future(app.handles.gate.lock()).await;
                        progress.at(Stage::Claim);
                        let last_served = &mut last_served;
                        let mut active = crate::send_future(app.active.lock()).await;
                        if active.contains_key(&id) {
                            continue;
                        }
                        let ceiling = crate::send_future(app.runtime.read())
                            .await
                            .scheduler
                            .max_active_runs;
                        if ceiling != 0 && active.len() >= ceiling {
                            break;
                        }
                        let capacity = Capacity { ceiling };
                        let permit = match app.slots.clone().try_acquire_owned() {
                            Ok(p) => p,
                            Err(_) => break,
                        };
                        let cancel = app.stop.child_token();
                        active.insert(id.clone(), cancel.clone());
                        // Revision shadow sampling reads this loop's runs in flight here.
                        super::shadow_sampling::SAMPLER.note_in_flight(active.len());
                        drop(active);
                        if run["context_hydration_pending"] == true {
                            let requester = run["requester_user_id"]
                                .as_str()
                                .unwrap_or(user_app.store.current_user_id());
                            let context = if requester == user_app.store.current_user_id() {
                                crate::send_future(
                                    user_app.store.context(run["session_id"].as_str().unwrap()),
                                )
                                .await
                            } else {
                                crate::send_future(user_app.store.shared_model_context(
                                    run["session_id"].as_str().unwrap(),
                                    requester,
                                ))
                                .await
                            };
                            match context {
                                Ok(mut input) => {
                                    // Keep saved notes beside the latest user turn as source data.
                                    if requester == user_app.store.current_user_id() {
                                        memory::insert(&mut input, run["memory_context"].as_str());
                                    }
                                    super::run::pair_unresolved_calls(&mut input);
                                    run["input"] = json!(input);
                                    run["context_hydration_pending"] = json!(false);
                                }
                                Err(error) => {
                                    tracing::warn!(run_id=%id,"Context hydration failed: {}",error);
                                    {
                                        let mut active =
                                            crate::send_future(app.active.lock()).await;
                                        active.remove(&id);
                                        super::shadow_sampling::SAMPLER
                                            .note_in_flight(active.len());
                                    }
                                    continue;
                                }
                            }
                        }
                        let generation = uuid();
                        if !matches!(
                            crate::send_future(user_app.store.claim_run_within(
                                &mut run,
                                &owner,
                                &generation,
                                capacity,
                            ))
                            .await,
                            Ok(true)
                        ) {
                            {
                                let mut active = crate::send_future(app.active.lock()).await;
                                active.remove(&id);
                                super::shadow_sampling::SAMPLER.note_in_flight(active.len());
                            }
                            super::step_counters::note(super::step_counters::Event::ClaimRefused);
                            // The requester's later runs wait behind this one (their places in
                            // line are later), so they are not tried again in this pass.
                            waiting.insert(requester_key);
                            // Nor in later passes, until a run ends or its account changes.
                            if let Some(known) = own_work.get_mut(
                                crate::ports::Records::current_user_id(user_app.store.records()),
                            ) {
                                known.refused.insert(id.clone(), releases);
                            }
                            continue;
                        }
                        *last_served = Some(requester_key.clone());
                        let mut cloned = user_app.clone();
                        cloned.chat_actor = run["requester_user_id"].as_str().map(str::to_owned);
                        let requester = cloned.actor().to_owned();
                        match crate::send_future(cloned.chat.resolve(
                            cloned.store.records(),
                            run["session_id"].as_str().unwrap_or(""),
                            &requester,
                        ))
                        .await
                        {
                            Ok(access) => {
                                // Served again: a count of earlier refusals starts over.
                                if let Some(fields) = run.as_object_mut() {
                                    fields.remove("refused_since");
                                }
                                cloned.chat_access = Some(access)
                            }
                            Err(_) => {
                                // #440: a refusal that lasts ends the run; one that can pass ends
                                // it after the configured time refused without a break. An error
                                // reading the access keeps the old path (tried again later).
                                let refused = crate::send_future(cloned.chat.live_access(
                                    cloned.store.records(),
                                    &requester,
                                    run["session_id"].as_str().unwrap_or(""),
                                    run["agent_id"].as_str().unwrap_or("shared_default"),
                                ))
                                .await;
                                // #519: the safety check stopped the agent.
                                let agent_stopped = refused
                                    .as_ref()
                                    .is_err_and(webagent_storage::agent_stop::is_stopped);
                                let refused = refused.ok();
                                if agent_stopped
                                    || refused
                                        .as_ref()
                                        .is_some_and(|access| access.blocked.is_some())
                                {
                                    // #432: the agent's owner is restricted. The run ends stopped
                                    // with the plain notice now, so it cannot start by surprise
                                    // once the owner is active again.
                                    run["status"] = json!("stopped");
                                    run["error"] = json!(super::failure::AGENT_UNAVAILABLE);
                                    if let Err(error) =
                                        crate::send_future(user_app.save(&mut run)).await
                                    {
                                        tracing::warn!(run_id = %id, %error, "Blocked run not stopped");
                                    }
                                } else if let Some(refusal) =
                                    refused.and_then(|access| access.refusal)
                                {
                                    let expiry = crate::send_future(app.runtime.read())
                                        .await
                                        .scheduler
                                        .refused_run_expiry_seconds;
                                    match super::failure::refused_run(
                                        refusal,
                                        run["refused_since"].as_u64(),
                                        crate::now(),
                                        expiry,
                                    ) {
                                        super::failure::RefusedRun::Stop(text) => {
                                            run["status"] = json!("stopped");
                                            run["error"] = json!(text);
                                        }
                                        super::failure::RefusedRun::Wait { since } => {
                                            run["refused_since"] = json!(since);
                                        }
                                    }
                                    if let Err(error) =
                                        crate::send_future(user_app.save(&mut run)).await
                                    {
                                        tracing::warn!(run_id = %id, %error, "Refused run not saved");
                                    }
                                }
                                // Not started: its place is free (recovery takes back a run that
                                // was not stopped above).
                                let _ =
                                    crate::send_future(user_app.store.release_run_place(&id)).await;
                                {
                                    let mut active = crate::send_future(app.active.lock()).await;
                                    active.remove(&id);
                                    super::shadow_sampling::SAMPLER.note_in_flight(active.len());
                                }
                                continue;
                            }
                        }
                        let lease_owner = owner.clone();
                        // Its log lines count for the run's owner, named again at each step
                        // once access is checked (docs/issue-reporting.md, "System failures").
                        let work_owner = webagent_issue_reporting::system::run_owner(&run);
                        tokio::spawn(webagent_issue_reporting::system::with_owner(
                            work_owner,
                            async move {
                                let epoch = run["lease_epoch"].as_i64().unwrap_or(0);
                                let watcher_store = cloned.store.clone();
                                let watcher_id = id.clone();
                                let watcher_generation = generation.clone();
                                let watcher_cancel = cancel.clone();
                                let watcher = tokio::spawn(async move {
                                    let mut renewed_at = std::time::Instant::now();
                                    loop {
                                        crate::send_future(tokio::time::sleep(
                                            Duration::from_secs(5),
                                        ))
                                        .await;
                                        if watcher_cancel.is_cancelled() {
                                            break;
                                        }
                                        let renewed =
                                            crate::send_future(watcher_store.renew_run_lease(
                                                &watcher_id,
                                                &watcher_generation,
                                                &lease_owner,
                                                epoch,
                                            ))
                                            .await;
                                        match &renewed {
                                            Ok(true) => renewed_at = std::time::Instant::now(),
                                            Ok(false) => {}
                                            Err(error) => tracing::warn!(
                                                run_id = %watcher_id,
                                                %error,
                                                "Run lease renewal failed; retrying while the lease holds"
                                            ),
                                        }
                                        if lease_lost(&renewed, renewed_at.elapsed()) {
                                            watcher_cancel.cancel();
                                            break;
                                        }
                                    }
                                });
                                if let Err(error) = crate::send_future(cloned.session_operation(
                                    run["session_id"].as_str().unwrap_or(""),
                                    cancel.clone(),
                                    Self::execute_run(
                                        cloned.clone(),
                                        id.clone(),
                                        generation,
                                        cancel.clone(),
                                    ),
                                ))
                                .await
                                {
                                    tracing::warn!(run_id=%id,"Run interrupted: {}",error);
                                    let _settle_guard =
                                        crate::send_future(cloned.step_hold(&id)).await;
                                    if let Ok(mut failed) =
                                        crate::send_future(cloned.run(&id)).await
                                    {
                                        if note_interrupt(&mut failed, &error.to_string()) {
                                            // The last attempt: say it was the database, if so.
                                            if status(&failed) == "paused" {
                                                super::failure::database_stop(
                                                    &mut failed,
                                                    &error,
                                                    "paused",
                                                );
                                            }
                                            if let Err(error) =
                                                crate::send_future(cloned.save(&mut failed)).await
                                            {
                                                tracing::warn!(run_id=%id,"Interrupt note not saved: {error}");
                                            }
                                        }
                                    }
                                }
                                cancel.cancel();
                                watcher.abort();
                                // Give back its place under the server's ceiling first, so a loop
                                // woken by the slot-freed hint finds it free.
                                if let Err(error) =
                                    crate::send_future(cloned.store.release_run_place(&id)).await
                                {
                                    tracing::warn!(run_id=%id, %error, "Run place not given back");
                                }
                                {
                                    let mut active = crate::send_future(cloned.active.lock()).await;
                                    active.remove(&id);
                                    super::shadow_sampling::SAMPLER.note_in_flight(active.len());
                                }
                                drop(permit);
                                // A run slot is free: runs waiting on a refused claim try again, in
                                // this loop and (a hint without an account) in the others.
                                RELEASES.fetch_add(1, Ordering::AcqRel);
                                crate::send_future(crate::wake::notify_slot_freed(
                                    &cloned.control_dir,
                                ))
                                .await;
                                crate::send_future(crate::wake::notify_account(
                                    &cloned.control_dir,
                                    crate::ports::Records::current_user_id(cloned.store.records()),
                                    crate::wake::Kind::Run,
                                ))
                                .await;
                            },
                        ));
                    }
                }
                progress.at(Stage::Idle);
                let fallback = if std::env::var("V3_DISPATCH_POLL_ONLY").as_deref() == Ok("1") {
                    crate::send_future(app.runtime.read())
                        .await
                        .scheduler
                        .poll_interval_ms
                } else {
                    5000
                };
                crate::send_future(crate::wake::wait(fallback, &app.stop)).await;
            }
            if let Some(listener) = wake_listener {
                listener.abort();
            }
            naming.abort();
            cleanup.abort();
            manager.abort();
            background.abort();
            keep_alive.abort();
            model_health.abort();
            modules.abort();
            heartbeat.abort();
            // Drain the writer before the process exits; runs still finishing afterwards
            // write directly.
            if let Some(writer) = writer {
                let stats =
                    crate::send_future(writer.stop(crate::usage_writer::STOP_DEADLINE)).await;
                tracing::info!(
                    written = stats.written,
                    commits = stats.commits,
                    full_waits = stats.full_waits,
                    failed_attempts = stats.failed_attempts,
                    left = stats.depth,
                    "Shared-database writer stopped"
                );
            }
        }
    }
}

/// C5 fair order: round-robin over requesters, each requester's runs in the order given
/// (admission order), with a rotating start: the first requester after `last` (the one the
/// loop served most recently, by id, wrapping), so no requester is always first or last.
pub fn fair_order<T>(items: Vec<(String, T)>, last: Option<&str>) -> Vec<(String, T)> {
    let mut lines: std::collections::BTreeMap<String, std::collections::VecDeque<T>> =
        std::collections::BTreeMap::new();
    for (requester, item) in items {
        lines.entry(requester).or_default().push_back(item);
    }
    let mut requesters: Vec<String> = lines.keys().cloned().collect();
    if let Some(last) = last {
        let start = requesters.partition_point(|id| id.as_str() <= last);
        let count = requesters.len().max(1);
        requesters.rotate_left(start % count);
    }
    let mut ordered = Vec::new();
    loop {
        let mut any = false;
        for requester in &requesters {
            if let Some(item) = lines.get_mut(requester).and_then(|line| line.pop_front()) {
                ordered.push((requester.clone(), item));
                any = true;
            }
        }
        if !any {
            return ordered;
        }
    }
}

/// QUEUE-LEVELS: `items` in the order the scheduler serves them: by level (`level_of`), lowest
/// number first, and inside each level in turn over requesters ([`fair_order`]). A run with no
/// level (no held slot row, or every run after a failed read) counts as Free's, the neutral place
/// such runs had before levels; only a guest-owned run's own row puts it last.
pub fn level_order<T>(
    items: Vec<(String, T)>,
    level_of: impl Fn(&T) -> Option<i64>,
    last: Option<&str>,
) -> Vec<(String, T)> {
    let mut levels: std::collections::BTreeMap<i64, Vec<(String, T)>> =
        std::collections::BTreeMap::new();
    for (requester, item) in items {
        let level = level_of(&item).unwrap_or(UNREAD_LEVEL);
        levels.entry(level).or_default().push((requester, item));
    }
    levels
        .into_values()
        .flat_map(|level| fair_order(level, last))
        .collect()
}

/// The level of a queued run whose level was not read: Free's.
const UNREAD_LEVEL: i64 = 2;

/// QUEUE-LEVELS: the level of each queued run in `ids` whose slot is held, from admission's slot
/// table: `queue_level` (the agent owner's plan when the slot was taken), or Plus's
/// ([`webagent_access::run_limits::PROMOTED_LEVEL`]) for a lower level once the run is past its
/// longest wait (`first_at`). A failed read gives no levels: every run is one group, as before
/// priority existed. One indexed query, as the paid-tier priority read before it.
pub async fn queue_levels(
    pool: &sqlx::SqlitePool,
    ids: &[&str],
) -> std::collections::HashMap<String, i64> {
    if ids.is_empty() {
        return std::collections::HashMap::new();
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        });
    let list = serde_json::to_string(ids).unwrap_or_else(|_| "[]".into());
    match sqlx::query_as::<_, (String, i64)>("SELECT run_id,CASE WHEN first_at<=?1 AND queue_level>?2 THEN ?2 ELSE queue_level END FROM requester_run_slots WHERE released=0 AND run_id IN (SELECT value FROM json_each(?3))")
        .bind(now)
        .bind(webagent_access::run_limits::PROMOTED_LEVEL)
        .bind(list)
        .fetch_all(pool)
        .await
    {
        Ok(levels) => levels.into_iter().collect(),
        Err(error) => {
            tracing::warn!("Run queue levels not read: {error}");
            std::collections::HashMap::new()
        }
    }
}

/// C7: how long an unchanged account's own work (commands, follow-ups, queue drain, approval
/// expiries, component restores and its queued runs' readiness) is taken as it was. The same
/// as the scheduler's slow fallback, so time-based steps (an approval expiry, a review past
/// its deadline) wait no longer than they did when nothing woke the loop.
const OWN_WORK: std::time::Duration = std::time::Duration::from_secs(5);

/// Runs this loop has ended (each gives back a run slot); a refused claim is tried again
/// once this or [`crate::wake::slots_freed`] (runs other loops ended) moves.
static RELEASES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// One queued run an account offered: its requester, the account's view, id and record.
struct Queued<V> {
    requester: String,
    view: V,
    id: String,
    run: Value,
}

/// An account's own work as a full scheduler pass left it.
struct OwnWork<V> {
    /// The account's `contents_mark` taken before that pass read it.
    mark: Option<u64>,
    at: std::time::Instant,
    queued: Vec<Queued<V>>,
    /// Runs whose claim was refused, with [`RELEASES`] at that pass.
    refused: std::collections::HashMap<String, u64>,
}

impl<V> OwnWork<V> {
    /// Still as that pass left it: nothing written since (same known mark) and recent.
    fn fresh(&self, mark: Option<u64>) -> bool {
        self.mark.is_some() && self.mark == mark && self.at.elapsed() < OWN_WORK
    }
}

/// Approval expiries this loop stored, so an unchanged one is not written on every pass.
static APPROVAL_EXPIRIES: std::sync::LazyLock<crate::due::Written> =
    std::sync::LazyLock::new(Default::default);

/// P1 cross-check, for tests: while on, an account the plain read found idle is still walked
/// in full, and every walk is recorded in [`DISPATCH_CROSS_CHECKS`] with the read's verdict and
/// whether the walk found work: a loop command acknowledged, a staged notice or a ledger that
/// is not idle (follow-up tick), a session with queued messages (drain), or a run to act on; a
/// failed step counts as found. A walk that found work after an idle verdict is a mismatch.
/// Off in production (one atomic load per visited account).
pub static DISPATCH_CROSS_CHECK: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
/// Each cross-checked walk: the account database file, the read's verdict (work) and whether
/// the walk found work.
pub static DISPATCH_CROSS_CHECKS: std::sync::Mutex<Vec<(std::path::PathBuf, bool, bool)>> =
    std::sync::Mutex::new(Vec::new());

fn note_cross_check<V: ScopedStorage>(records: &V, read_work: bool, found_work: bool) {
    let file = ScopedStorage::user_pool(records)
        .connect_options()
        .get_filename()
        .to_path_buf();
    if found_work && !read_work {
        tracing::warn!(
            ?file,
            "Dispatch cross-check: a full walk found work the plain read missed"
        );
    }
    if let Ok(mut checks) = DISPATCH_CROSS_CHECKS.lock() {
        checks.push((file, read_work, found_work));
    }
}

/// dispatch_work release 1 comparison counts, per kind ([`webagent_storage::dispatch_work::KINDS`]):
/// [table missed, table extra]. "Missed": the plain read (or, for follow-up ledgers, the
/// visit) found work the table had no due row for; "extra": the table had a row the plain read
/// did not find. Either can be a write landing between the two reads.
static TABLE_COMPARE: [[std::sync::atomic::AtomicU64; 2]; 5] = [
    [
        std::sync::atomic::AtomicU64::new(0),
        std::sync::atomic::AtomicU64::new(0),
    ],
    [
        std::sync::atomic::AtomicU64::new(0),
        std::sync::atomic::AtomicU64::new(0),
    ],
    [
        std::sync::atomic::AtomicU64::new(0),
        std::sync::atomic::AtomicU64::new(0),
    ],
    [
        std::sync::atomic::AtomicU64::new(0),
        std::sync::atomic::AtomicU64::new(0),
    ],
    [
        std::sync::atomic::AtomicU64::new(0),
        std::sync::atomic::AtomicU64::new(0),
    ],
];
/// Comparisons made, and comparison reads that failed.
static TABLE_COMPARES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static TABLE_COMPARE_ERRORS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Accounts with a follow-up ledger the plain read counts but the table does not: an idle
/// ledger (expected). A ledger with work and no row is counted as missed by the visit.
static FOLLOWUP_IDLE_LEDGERS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Count one account's comparison ((plain read, table) per kind) and warn about a
/// disagreement at most once a minute per account.
fn note_table_compare(
    warned: &mut std::collections::HashMap<String, std::time::Instant>,
    user: &str,
    kinds: &[(bool, bool); 5],
) {
    TABLE_COMPARES.fetch_add(1, Ordering::Relaxed);
    for (index, (read, table)) in kinds.iter().enumerate() {
        match (read, table, index) {
            (true, false, 4) => {
                FOLLOWUP_IDLE_LEDGERS.fetch_add(1, Ordering::Relaxed);
            }
            (true, false, _) => note_table_miss(warned, user, index),
            (false, true, _) => {
                TABLE_COMPARE[index][1].fetch_add(1, Ordering::Relaxed);
                warn_table(warned, user, index, "extra");
            }
            _ => {}
        }
    }
}

fn note_table_miss(
    warned: &mut std::collections::HashMap<String, std::time::Instant>,
    user: &str,
    index: usize,
) {
    TABLE_COMPARE[index][0].fetch_add(1, Ordering::Relaxed);
    warn_table(warned, user, index, "missed");
}

/// At most one warning per account per minute.
fn warn_table(
    warned: &mut std::collections::HashMap<String, std::time::Instant>,
    user: &str,
    index: usize,
    direction: &'static str,
) {
    let now = std::time::Instant::now();
    if warned
        .get(user)
        .is_some_and(|at| now.saturating_duration_since(*at) < Duration::from_secs(60))
    {
        return;
    }
    warned.insert(user.to_owned(), now);
    tracing::warn!(
        account = user,
        kind = webagent_storage::dispatch_work::KINDS[index],
        direction,
        "dispatch_work table disagrees with the plain read (or work was written between them)"
    );
}

/// P1 fallback: whether an account the read found idle is due a full visit. Only the time of
/// each account's last full visit is kept. An account seen for the first time is given a
/// last visit spread over the interval by a hash of its id, so accounts that appear together
/// (for example at loop start) do not all fall due in the same pass. 0 = never.
fn fallback_due(
    last: &mut std::collections::HashMap<String, std::time::Instant>,
    user: &str,
    interval: Duration,
    now: std::time::Instant,
) -> bool {
    if interval.is_zero() {
        return false;
    }
    if let Some(at) = last.get(user) {
        return now.saturating_duration_since(*at) >= interval;
    }
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    user.hash(&mut hasher);
    let span = u64::try_from(interval.as_millis())
        .unwrap_or(u64::MAX)
        .max(1);
    let offset = Duration::from_millis(hasher.finish() % span);
    last.insert(user.to_owned(), now.checked_sub(offset).unwrap_or(now));
    false
}

/// Kinds of own work a full visit can find, in the order counters report them.
const WORK_KINDS: [&str; 4] = ["loop_commands", "followups", "messages", "runs"];
/// Fallback full visits of accounts the read found idle, in this process.
static FALLBACK_VISITS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Fallback visits that found work the read said was absent, by kind ([`WORK_KINDS`]).
static FALLBACK_MISSES: [std::sync::atomic::AtomicU64; 4] = [
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
];

/// The kinds a full visit found ([`WORK_KINDS`] names); a failed step counts as found.
fn found_kinds(commands: bool, followups: bool, messages: bool, runs: bool) -> Vec<&'static str> {
    [commands, followups, messages, runs]
        .into_iter()
        .zip(WORK_KINDS)
        .filter_map(|(found, kind)| found.then_some(kind))
        .collect()
}

/// Fallback visits of accounts the `dispatch_work` table said were idle that found work anyway
/// (release 2, source `table`), by kind ([`WORK_KINDS`]).
static TABLE_MISSES: [std::sync::atomic::AtomicU64; 4] = [
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
];
/// Table visit reads that gave no verdict (table or trigger missing, read failed), so the
/// plain read decided.
static TABLE_READ_FALLBACKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The source that decides visits this pass: the table only while the fallback visit is on.
/// The plain read also visits an account this process has not scanned yet (queues older than
/// the markers); with the table that scan waits for the fallback visit, so with the fallback
/// off (`idle_full_visit_seconds` = 0) the plain read decides.
fn visit_source(
    source: config::DispatchWorkSource,
    idle_full_visit: Duration,
) -> config::DispatchWorkSource {
    if idle_full_visit.is_zero() {
        config::DispatchWorkSource::PlainRead
    } else {
        source
    }
}

/// The table's verdict, or `None` (counted) when the plain read must decide instead.
fn table_verdict(read: Result<Option<bool>>) -> Option<bool> {
    let verdict = match read {
        Ok(verdict) => verdict,
        Err(error) => {
            tracing::debug!(%error, "dispatch_work table read failed; the plain read decides");
            None
        }
    };
    if verdict.is_none() {
        TABLE_READ_FALLBACKS.fetch_add(1, Ordering::Relaxed);
    }
    verdict
}

/// A fallback visit found work the read (the plain read, or the table when it decided) missed,
/// or that was written between the read and the walk (a false alarm): one warning naming the
/// kinds, counted under `fallback_misses` or `table_misses`.
fn note_fallback_miss(user: &str, kinds: &[&'static str], by_table: bool) {
    tracing::warn!(
        account = user,
        ?kinds,
        by_table,
        "Dispatch fallback visit found work the plain read missed or that arrived since"
    );
    let counts = if by_table {
        &TABLE_MISSES
    } else {
        &FALLBACK_MISSES
    };
    for kind in kinds {
        if let Some(index) = WORK_KINDS.iter().position(|known| known == kind) {
            counts[index].fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// This process's P1 counters for the loop counters row: fallback full visits of idle
/// accounts, and those that found work the read missed, by kind.
pub fn dispatch_work_snapshot() -> Value {
    let by_work_kind =
        |counts: &[std::sync::atomic::AtomicU64; 4]| -> serde_json::Map<String, Value> {
            WORK_KINDS
                .iter()
                .zip(counts)
                .map(|(kind, count)| ((*kind).to_owned(), json!(count.load(Ordering::Relaxed))))
                .collect()
        };
    let kinds = webagent_storage::dispatch_work::KINDS;
    let by_kind = |direction: usize| -> serde_json::Map<String, Value> {
        kinds
            .iter()
            .zip(&TABLE_COMPARE)
            .map(|(kind, counts)| {
                (
                    (*kind).to_owned(),
                    json!(counts[direction].load(Ordering::Relaxed)),
                )
            })
            .collect()
    };
    json!({
        "fallback_visits": FALLBACK_VISITS.load(Ordering::Relaxed),
        "fallback_misses": by_work_kind(&FALLBACK_MISSES),
        "table_misses": by_work_kind(&TABLE_MISSES),
        "table_read_fallbacks": TABLE_READ_FALLBACKS.load(Ordering::Relaxed),
        "table": {
            "compares": TABLE_COMPARES.load(Ordering::Relaxed),
            "errors": TABLE_COMPARE_ERRORS.load(Ordering::Relaxed),
            "install_errors": webagent_storage::dispatch_work::install_errors(),
            "followup_idle_ledgers": FOLLOWUP_IDLE_LEDGERS.load(Ordering::Relaxed),
            "missed": by_kind(0),
            "extra": by_kind(1),
        },
    })
}

/// P1: whether this process last stored `account`'s approval expiry as none. Otherwise the
/// pass still has an expiry to store or clear, which is work for the account.
fn expiry_settled(expiries: &crate::due::Written, account: &str) -> bool {
    expiries.is_current(account, crate::due::APPROVAL, None)
}

/// P1's decision: the account is visited (gated, its own-work steps run) unless its approval
/// expiry is settled and the plain read succeeded and found nothing. A failed read is work.
fn visit_account(expiry_settled: bool, read: &Result<bool>) -> bool {
    !expiry_settled || !matches!(read, Ok(false))
}

/// Failed executions of one turn before the run pauses instead of being recovered again.
const MAX_INTERRUPTS: u64 = 3;
/// Shown on a new run the account's full storage keeps waiting.
const STORAGE_FULL: &str = "Storage is full, so this run is waiting to start. It starts by itself once space is freed from the storage meter on the Sessions page.";

/// Note or clear the storage-full wait on a queued run; true when the run changed.
fn hold_for_storage(run: &mut Value, full: bool) -> bool {
    let noted = run["error"] == STORAGE_FULL;
    if full && !noted {
        run["error"] = json!(STORAGE_FULL);
        true
    } else if !full && noted {
        if let Some(fields) = run.as_object_mut() {
            fields.remove("error");
        }
        true
    } else {
        false
    }
}

/// Record a failed execution on an active run so the chat shows it. A run that fails the same
/// turn `MAX_INTERRUPTS` times pauses with the error; a new turn starts the count again.
fn note_interrupt(run: &mut Value, error: &str) -> bool {
    if !matches!(status(run), "running" | "queued") {
        return false;
    }
    let count = if run["interrupts"]["turn"] == run["turns"] {
        run["interrupts"]["count"].as_u64().unwrap_or(0) + 1
    } else {
        1
    };
    run["interrupts"] = json!({"turn":run["turns"],"count":count});
    if count >= MAX_INTERRUPTS {
        run["status"] = json!("paused");
        run["error"] = json!(format!("Paused after {count} failed attempts: {error}"));
    } else {
        run["error"] = json!(format!(
            "Retrying ({count} of {MAX_INTERRUPTS} attempts failed): {error}"
        ));
    }
    true
}

/// Whether a loop whose last written heartbeat is `since` old still counts as live
/// ([`crate::repository::MEMBER_FRESH_SECONDS`]), so a write refused by a busy database is only
/// late (#515, #620).
fn beat_in_time(since: Duration) -> bool {
    since.as_secs() < crate::repository::MEMBER_FRESH_SECONDS.unsigned_abs()
}

/// How long after its last successful renewal a run survives failed renewals. The lease
/// lasts 90 seconds and is renewed every 5, so this leaves room for a last attempt before it lapses.
const LEASE_RENEWAL_GRACE: Duration = Duration::from_secs(80);

/// Whether the lease watcher must stop its run: a renewal that found the run no longer
/// owned stops it at once; a renewal that failed (a busy database) stops it only once the
/// last successful renewal is too old for the lease to still hold.
fn lease_lost(renewed: &anyhow::Result<bool>, since_renewed: Duration) -> bool {
    match renewed {
        Ok(owned) => !owned,
        Err(_) => since_renewed >= LEASE_RENEWAL_GRACE,
    }
}

#[cfg(test)]
mod lease_tests {
    use super::lease_lost;
    use std::time::Duration;

    #[test]
    fn a_failed_renewal_keeps_the_run_until_the_lease_would_lapse() {
        let busy = || Err(anyhow::anyhow!("database is locked"));
        assert!(!lease_lost(&Ok(true), Duration::from_secs(0)));
        assert!(lease_lost(&Ok(false), Duration::from_secs(0)));
        assert!(!lease_lost(&busy(), Duration::from_secs(5)));
        assert!(!lease_lost(&busy(), Duration::from_secs(75)));
        assert!(lease_lost(&busy(), Duration::from_secs(80)));
    }
}

#[cfg(test)]
mod storage_wait_tests {
    use super::{hold_for_storage, STORAGE_FULL};
    use serde_json::json;

    #[test]
    fn a_run_waits_while_storage_is_full_and_starts_once_space_frees() {
        let mut run = json!({"status":"queued"});
        assert!(!hold_for_storage(&mut run, false));
        assert!(hold_for_storage(&mut run, true));
        assert_eq!(run["status"], "queued");
        assert_eq!(run["error"], STORAGE_FULL);
        assert!(!hold_for_storage(&mut run, true));
        assert!(hold_for_storage(&mut run, false));
        assert_eq!(run["status"], "queued");
        assert!(run.get("error").is_none());
        let mut other = json!({"status":"queued","error":"Retrying"});
        assert!(!hold_for_storage(&mut other, false));
        assert_eq!(other["error"], "Retrying");
    }
}

#[cfg(test)]
mod interrupt_tests {
    use super::note_interrupt;
    use serde_json::json;

    #[test]
    fn requesters_are_served_in_turn_from_a_rotating_start() {
        let queued = |pairs: &[(&str, u32)]| -> Vec<(String, u32)> {
            pairs.iter().map(|(r, n)| ((*r).to_owned(), *n)).collect()
        };
        // Account order put "a" (three runs) before the guest "z"; turns alternate instead.
        let items = queued(&[("a", 1), ("a", 2), ("a", 3), ("b", 4), ("z", 5)]);
        let order: Vec<u32> = super::fair_order(items.clone(), None)
            .into_iter()
            .map(|(_, n)| n)
            .collect();
        assert_eq!(order, vec![1, 4, 5, 2, 3]);
        // After "a" was served, the next pass starts with "b"; after "z", it wraps to "a".
        let after_a: Vec<u32> = super::fair_order(items.clone(), Some("a"))
            .into_iter()
            .map(|(_, n)| n)
            .collect();
        assert_eq!(after_a, vec![4, 5, 1, 2, 3]);
        let after_z: Vec<String> = super::fair_order(items, Some("z"))
            .into_iter()
            .map(|(r, _)| r)
            .collect();
        assert_eq!(after_z[0], "a");
        assert!(super::fair_order::<u32>(Vec::new(), Some("a")).is_empty());
    }

    #[test]
    fn repeated_failures_on_one_turn_pause_the_run() {
        let mut run = json!({"status":"running","turns":4});
        assert!(note_interrupt(&mut run, "boom"));
        assert_eq!(run["error"], "Retrying (1 of 3 attempts failed): boom");
        assert!(note_interrupt(&mut run, "boom"));
        assert_eq!(run["status"], "running");
        assert!(note_interrupt(&mut run, "boom"));
        assert_eq!(run["status"], "paused");
        assert_eq!(run["error"], "Paused after 3 failed attempts: boom");
    }

    #[test]
    fn a_new_turn_restarts_the_count_and_settled_runs_are_left_alone() {
        let mut run = json!({"status":"running","turns":4,"interrupts":{"turn":4,"count":2}});
        run["turns"] = json!(5);
        note_interrupt(&mut run, "boom");
        assert_eq!(run["interrupts"]["count"], 1);
        assert_eq!(run["status"], "running");
        let mut cancelled = json!({"status":"cancelled","turns":5});
        assert!(!note_interrupt(&mut cancelled, "boom"));
        assert!(cancelled.get("error").is_none());
    }
}

#[cfg(test)]
mod dispatch_work_tests {
    use super::{expiry_settled, level_order, visit_account};
    use std::time::{Duration, Instant};

    /// P1 fallback: an idle account is first given a spread last visit, falls due once the
    /// interval has passed since its last full visit and not before, and 0 turns it off.
    #[test]
    fn an_idle_account_falls_due_once_the_interval_passes_and_never_at_zero() {
        let mut last = std::collections::HashMap::new();
        let start = Instant::now() + Duration::from_secs(10_000);
        let interval = Duration::from_secs(60);
        assert!(!super::fallback_due(&mut last, "a", interval, start));
        let spread = start.duration_since(last["a"]);
        assert!(spread < interval);
        let due_at = start + (interval - spread);
        assert!(!super::fallback_due(
            &mut last,
            "a",
            interval,
            due_at - Duration::from_millis(1)
        ));
        assert!(super::fallback_due(&mut last, "a", interval, due_at));
        // A full visit restarts the interval.
        last.insert("a".to_owned(), due_at);
        assert!(!super::fallback_due(
            &mut last,
            "a",
            interval,
            due_at + Duration::from_secs(59)
        ));
        assert!(super::fallback_due(
            &mut last,
            "a",
            interval,
            due_at + Duration::from_secs(60)
        ));
        let mut off = std::collections::HashMap::new();
        for later in [0, 60, 3_600] {
            assert!(!super::fallback_due(
                &mut off,
                "a",
                Duration::ZERO,
                start + Duration::from_secs(later)
            ));
        }
        assert!(off.is_empty());
    }

    /// P1 fallback: different accounts first seen together get different spread offsets.
    #[test]
    fn first_fallback_visits_are_spread_over_the_interval() {
        let mut last = std::collections::HashMap::new();
        let now = Instant::now() + Duration::from_secs(10_000);
        for n in 0..50 {
            super::fallback_due(&mut last, &format!("user{n}"), Duration::from_secs(60), now);
        }
        let offsets: std::collections::HashSet<_> = last.values().collect();
        assert!(offsets.len() > 40, "{}", offsets.len());
    }

    /// dispatch_work release 1: a disagreement is counted by kind and direction, an idle
    /// follow-up ledger is counted apart, and an account warns at most once a minute.
    #[test]
    fn table_disagreements_are_counted_by_kind_and_direction() {
        let count = |v: &serde_json::Value, side: &str, kind: &str| {
            v["table"][side][kind].as_u64().unwrap()
        };
        let before = super::dispatch_work_snapshot();
        let mut warned = std::collections::HashMap::new();
        super::note_table_compare(
            &mut warned,
            "a",
            &[
                (true, false),
                (false, true),
                (true, true),
                (false, false),
                (true, false),
            ],
        );
        assert!(warned.contains_key("a"));
        let first = warned["a"];
        super::note_table_miss(&mut warned, "a", 4);
        assert_eq!(warned["a"], first, "a second warning within a minute");
        let after = super::dispatch_work_snapshot();
        for (side, kind, added) in [
            ("missed", "run", 1),
            ("extra", "command", 1),
            ("missed", "messages", 0),
            ("extra", "messages", 0),
            ("missed", "followup", 1),
        ] {
            assert!(
                count(&after, side, kind) >= count(&before, side, kind) + added,
                "{side} {kind}"
            );
        }
        assert!(
            after["table"]["followup_idle_ledgers"].as_u64().unwrap()
                > before["table"]["followup_idle_ledgers"].as_u64().unwrap()
        );
    }

    /// P1 fallback: a miss is counted by kind and shows in the loop counters snapshot.
    #[test]
    fn a_fallback_miss_is_counted_by_kind() {
        let before = super::dispatch_work_snapshot();
        let kinds = super::found_kinds(false, true, false, true);
        assert_eq!(kinds, ["followups", "runs"]);
        super::note_fallback_miss("a", &kinds, false);
        let after = super::dispatch_work_snapshot();
        for (kind, added) in [
            ("loop_commands", 0),
            ("followups", 1),
            ("messages", 0),
            ("runs", 1),
        ] {
            let count = |v: &serde_json::Value| v["fallback_misses"][kind].as_u64().unwrap();
            assert!(count(&after) >= count(&before) + added, "{kind}");
        }
        assert!(super::found_kinds(false, false, false, false).is_empty());
    }

    /// dispatch_work release 2: a row the table lacked, found by the fallback visit, is counted
    /// as a table miss by kind (not as a plain-read miss).
    #[test]
    fn a_missing_table_row_found_by_the_fallback_visit_is_counted_as_a_table_miss() {
        let before = super::dispatch_work_snapshot();
        super::note_fallback_miss("a", &super::found_kinds(false, false, true, false), true);
        let after = super::dispatch_work_snapshot();
        let count = |v: &serde_json::Value, side: &str| v[side]["messages"].as_u64().unwrap();
        assert!(count(&after, "table_misses") > count(&before, "table_misses"));
    }

    /// dispatch_work release 2: the table decides only while the fallback visit is on.
    #[test]
    fn the_table_decides_only_while_the_fallback_visit_is_on() {
        use crate::runtime::config::DispatchWorkSource::{PlainRead, Table};
        let minute = std::time::Duration::from_secs(60);
        assert_eq!(super::visit_source(Table, minute), Table);
        assert_eq!(
            super::visit_source(Table, std::time::Duration::ZERO),
            PlainRead
        );
        assert_eq!(super::visit_source(PlainRead, minute), PlainRead);
    }

    /// dispatch_work release 2: the table decides only with a verdict; a missing table or
    /// trigger, or a failed read, gives none (counted), so the plain read decides.
    #[test]
    fn the_table_decides_only_with_a_verdict() {
        let fallbacks = |v: &serde_json::Value| v["table_read_fallbacks"].as_u64().unwrap();
        let before = super::dispatch_work_snapshot();
        assert_eq!(super::table_verdict(Ok(Some(true))), Some(true));
        assert_eq!(super::table_verdict(Ok(Some(false))), Some(false));
        assert_eq!(super::table_verdict(Ok(None)), None);
        assert_eq!(
            super::table_verdict(Err(anyhow::anyhow!("no such table: dispatch_work"))),
            None
        );
        assert!(fallbacks(&super::dispatch_work_snapshot()) >= fallbacks(&before) + 2);
    }

    /// P1: a read that found work, or failed, keeps the account visited; only a successful
    /// read that found nothing, with the approval expiry settled, skips it.
    #[test]
    fn only_a_clean_empty_read_with_a_settled_expiry_skips_the_account() {
        assert!(!visit_account(true, &Ok(false)));
        assert!(visit_account(true, &Ok(true)));
        assert!(visit_account(
            true,
            &Err(anyhow::anyhow!("database is locked"))
        ));
        assert!(visit_account(false, &Ok(false)));
    }

    /// QUEUE-LEVELS: levels first (Administrator 0 before Plus 1, Free 2, guest-owned 3), and
    /// inside each level the requesters take turns; no level read means one group.
    #[test]
    fn runs_are_served_by_level_and_in_turn_inside_a_level() {
        let item = |requester: &str, run: &str, level: Option<i64>| {
            (requester.to_owned(), (run.to_owned(), level))
        };
        let runs = vec![
            item("g", "guest-1", Some(3)),
            item("a", "free-a1", Some(2)),
            item("a", "free-a2", Some(2)),
            item("b", "free-b1", Some(2)),
            item("p", "plus-1", Some(1)),
            item("x", "admin-1", Some(0)),
            item("n", "unread", None),
        ];
        let order = |runs: Vec<(String, (String, Option<i64>))>, levels: bool| {
            level_order(runs, |(_, level)| level.filter(|_| levels), None)
                .into_iter()
                .map(|(_, (run, _))| run)
                .collect::<Vec<_>>()
        };
        // A run with no level read stands with Free (its neutral place before levels).
        assert_eq!(
            order(runs.clone(), true),
            ["admin-1", "plus-1", "free-a1", "free-b1", "unread", "free-a2", "guest-1"]
        );
        // A failed read gives no levels: one group, in turn over requesters as before.
        assert_eq!(
            order(runs, false),
            ["free-a1", "free-b1", "guest-1", "unread", "plus-1", "admin-1", "free-a2"]
        );
    }

    /// P1: an approval expiry this process has not stored as none (after a restart, or while a
    /// stored expiry is still set) is work, so the pass stores or clears it; once cleared it
    /// no longer is.
    #[tokio::test]
    async fn an_expiry_not_yet_cleared_is_work_until_the_pass_clears_it() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        crate::due::schema(&pool).await.unwrap();
        let written = crate::due::Written::default();
        assert!(!expiry_settled(&written, "u1"));
        written
            .set(&pool, "u1", crate::due::APPROVAL, Some(5))
            .await
            .unwrap();
        assert!(!expiry_settled(&written, "u1"));
        written
            .set(&pool, "u1", crate::due::APPROVAL, None)
            .await
            .unwrap();
        assert!(expiry_settled(&written, "u1"));
        assert!(!expiry_settled(&written, "u2"));
    }
}
