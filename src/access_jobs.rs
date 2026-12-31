//! Access background jobs that still need root code: the periodic tier-end pass, which also resumes
//! limited runs through the chat command handler and runs the guest and hidden-session expiry passes (root split AA1
//! moved the rest of the access handlers into `webagent-app-access`).
use crate::api::message_admission::resume_blocked;
use crate::*;
use anyhow::Context;
use webagent_access::authority::Refusal;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_engine::balance_wait::{self, Retries, Row, Step};
use webagent_manager::storage::RecordEffects;
use webagent_models::catalog_switch::{neutral, refusal_text, CatalogBlocked, CatalogReason};

/// Return accounts whose tier has ended to Free, deliver owner alerts, resume limited runs and
/// those that waited for their payer's balance, and expire guests, every minute until the API
/// stops. Each pass reads only the `account_due` rows (or `balance_waits` rows) that are due,
/// never every account.
pub(crate) async fn tier_end_service(app: App) {
    let mut retries = Retries::default();
    loop {
        tokio::select! {
            () = app.stop.cancelled() => break,
            () = tokio::time::sleep(crate::phase3_api::TIER_END_TICK) => {}
        }
        if let Err(error) = crate::phase3_api::end_due_tiers(&app, crate::now()).await {
            tracing::warn!(%error, "Tier end pass failed");
        }
        if let Err(error) = crate::phase3_api::deliver_owner_alerts(&app, crate::now()).await {
            tracing::warn!(%error, "Owner alert pass failed");
        }
        if let Err(error) = resume_limited_runs(&app, crate::now()).await {
            tracing::warn!(%error, "Limit resume pass failed");
        }
        if let Err(error) = resume_waiting_runs(&app, &mut retries, crate::now()).await {
            tracing::warn!(%error, "Balance resume pass failed");
        }
        if let Err(error) = crate::guest_retention::pass(&app, crate::now()).await {
            tracing::warn!(%error, "Guest expiry pass failed");
        }
        if let Err(error) = crate::api::designer::expire_due(&app, crate::now()).await {
            tracing::warn!(%error, "Hidden designer session pass failed");
        }
    }
}

/// The hourly pass over requests for staff (docs/shared-conversations.md): one reminder, the end of
/// those nobody took in time, and alerts whose request is gone.
pub(crate) async fn help_alerts_service(app: App) {
    use webagent_chat_host_storage::help_alerts;
    loop {
        tokio::select! {
            () = app.stop.cancelled() => break,
            () = tokio::time::sleep(std::time::Duration::from_secs(3600)) => {}
        }
        let app = &app;
        let end = |ran_out: help_alerts::RanOut| async move {
            let (owner, sid) = (&ran_out.owner_id, &ran_out.session_id);
            crate::api::shared_staff::end_ran_out(app, owner, sid, &ran_out.request_id).await
        };
        if let Err(error) = help_alerts::pass(&app.store.0, crate::now(), end).await {
            tracing::warn!(%error, "Help request pass failed");
        }
    }
}

/// Resume each due account's runs that paused at a daily limit, now that the day has turned,
/// through the normal resume control (it checks the limits again). Only paused runs are read
/// (plain run index), and only those the account itself requested.
pub(crate) async fn resume_limited_runs(app: &App, now: u64) -> anyhow::Result<usize> {
    let pool = &app.store.app_pool;
    let mut resumed = 0;
    for user in webagent_engine::due::passed(pool, webagent_engine::due::LIMIT_RESUME, now).await? {
        let mut next = None;
        match app.store.for_user(&user).await {
            Ok(store) => {
                let paused: Vec<String> =
                    sqlx::query_scalar("SELECT id FROM run_index WHERE status='paused'")
                        .fetch_all(&store.pool)
                        .await
                        .unwrap_or_default();
                let mut scoped = app.clone();
                scoped.store = store;
                for id in paused {
                    let Ok(run) = scoped.run(&id).await else {
                        continue;
                    };
                    let limited = run["error"]
                        .as_str()
                        .is_some_and(|error| error.starts_with("Daily usage limit reached"));
                    if !limited || run["requester_user_id"].as_str().is_some_and(|r| r != user) {
                        continue;
                    }
                    let request =
                        format!("limit-resume-{}", webagent_engine::usage_ledger::day(now));
                    match crate::command(
                        State(scoped.clone()),
                        Path((id.clone(), "resume".to_owned())),
                        Json(json!({"client_request_id":request})),
                    )
                    .await
                    {
                        Ok(_) => resumed += 1,
                        // The payer's catalog switch: another try changes nothing before their
                        // balance does, so the run waits for that instead.
                        Err(error) if refusal_text(&error.1).is_some() => {
                            if let Err(error) = wait_for_balance(&scoped, &user, run).await {
                                tracing::warn!(run = %id, %error, "Refused run not updated");
                                next = Some(now.saturating_add(crate::phase3_api::TIER_END_RETRY));
                            }
                        }
                        Err(error) => {
                            tracing::warn!(run = %id, error = %error.1, "Limited run not resumed");
                            next = Some(now.saturating_add(crate::phase3_api::TIER_END_RETRY));
                        }
                    }
                }
            }
            Err(error) => {
                tracing::warn!(%error, "Limited runs not read; trying again later");
                next = Some(now.saturating_add(crate::phase3_api::TIER_END_RETRY));
            }
        }
        webagent_engine::due::set(pool, &user, webagent_engine::due::LIMIT_RESUME, next).await?;
    }
    Ok(resumed)
}

/// Turns a daily-limit pause of `user`'s own `run`, whose agent has no model now, into a wait for
/// the payer's balance. One whose model stays closed whatever they pay stops
/// ([`balance_wait::wait_for`]).
async fn wait_for_balance(app: &App, user: &str, mut run: Value) -> anyhow::Result<()> {
    let sid = run["session_id"].as_str().unwrap_or_default();
    let agent = run["agent_id"].as_str().unwrap_or("shared_default");
    let access = crate::shared_chat::live_access(&app.store, user, sid, agent).await?;
    // The chat's own pick first: its models may be closed whatever the balance is.
    let picked = resume_blocked(app, sid, agent).await.unwrap_or_default();
    let blocked = picked
        .or_else(|| CatalogBlocked::of_choice(&access))
        .context("Catalog models may run again")?;
    let pool = &app.store.app_pool;
    balance_wait::wait_for(pool, user, &mut run, &blocked.error()).await?;
    app.save(&mut run).await
}

/// Continues the runs whose payer's catalog models may run again, each once, through the normal
/// Resume (it picks the models again) and as the person who asked. Returns how many went on. A
/// run whose models were closed to its payer meanwhile stops: no balance continues it.
pub(crate) async fn resume_waiting_runs(
    app: &App,
    retries: &mut Retries,
    now: u64,
) -> anyhow::Result<usize> {
    let pool = &app.store.app_pool;
    let (mut ready, mut refused, mut bridges_closed) = (Vec::new(), Vec::new(), false);
    for payer in balance_wait::payers(pool, now).await? {
        match app.store.access_repository().owner_catalog(&payer).await {
            Ok(catalog) if catalog.allowed => ready.push(payer),
            Ok(catalog) => {
                bridges_closed = catalog.bridges_closed;
                refused.push(payer);
            }
            Err(error) => tracing::warn!(%error, "Catalog switch of a payer not read"),
        }
    }
    let mut resumed = 0;
    for row in retries.next_rows(pool, &ready, now).await? {
        // Every hop into an account's own chat is one boundary future.
        match webagent_boundary::future(resume_waiting_run(app, &row, now)).await {
            Ok(Step::Resume) => {
                resumed += 1;
                balance_wait::remove(pool, &row).await?;
            }
            Ok(Step::Remove) => balance_wait::remove(pool, &row).await?,
            Ok(Step::Keep) => {}
            Err(error) => {
                tracing::warn!(run = %row.run_id, %error, "Waiting run not resumed; trying again");
                retries.later(&row, now);
            }
        }
    }
    if !refused.is_empty() {
        let roster = app.store.models_repository().platform_roster().await?;
        let revision = roster.and_then(|roster| roster.published_revision);
        let seen = (revision.unwrap_or(0), bridges_closed);
        for row in retries.closed_rows(pool, &refused, seen).await? {
            let checked = webagent_boundary::future(stop_if_closed(app, &row, now)).await;
            if let Err(error) = checked {
                tracing::warn!(run = %row.run_id, %error, "Models of a waiting run not checked");
                retries.closed_later(row, now);
            }
        }
    }
    Ok(resumed)
}

/// The waiting run of `row` with the app as the person who asked, when it still waits; else what
/// to do with the row.
async fn waiting_run(app: &App, row: &Row, now: u64) -> anyhow::Result<Result<(App, Value), Step>> {
    let mut scoped = app.clone();
    scoped.store = app.store.for_user(&row.account).await?;
    scoped.chat_access = None;
    let run = scoped.store.get(&key("run", &row.run_id)).await?;
    let step = balance_wait::step(row, run.as_ref(), now);
    let Some(run) = run.filter(|_| step == Step::Resume) else {
        return Ok(Err(step));
    };
    let requester = run["requester_user_id"].as_str().unwrap_or(&row.account);
    scoped.chat_actor = (requester != row.account).then(|| requester.to_owned());
    Ok(Ok((scoped, run)))
}

/// Stops the waiting run of `row` when all its models are for administrators only now and its
/// payer is none, and removes the row. The row of someone who may no longer use the agent goes too.
async fn stop_if_closed(app: &App, row: &Row, now: u64) -> anyhow::Result<()> {
    let Ok((scoped, run)) = waiting_run(app, row, now).await? else {
        return Ok(());
    };
    if may_continue(&scoped, row, &run).await? {
        stop_closed(&scoped, row, run).await?;
    } else {
        balance_wait::remove(&app.store.app_pool, row).await?;
    }
    Ok(())
}

/// Whether the person the waiting `run` of `row` is for may still use its agent and its chat.
async fn may_continue(app: &App, row: &Row, run: &Value) -> anyhow::Result<bool> {
    let requester = run["requester_user_id"].as_str().unwrap_or(&row.account);
    let sid = run["session_id"].as_str().unwrap_or_default();
    let access = crate::shared_chat::live_access(&app.store, requester, sid, &row.agent_id).await?;
    let lost = matches!(
        access.refusal,
        Some(Refusal::AccessLost | Refusal::AgentGone)
    );
    Ok(!lost && app.store.run_chat_exists(run).await?)
}

/// [`stop_if_closed`] for a `run` already read; whether it stopped.
async fn stop_closed(app: &App, row: &Row, mut run: Value) -> anyhow::Result<bool> {
    let sid = run["session_id"].as_str().unwrap_or_default();
    let Some(blocked) = resume_blocked(app, sid, &row.agent_id)
        .await?
        .filter(|blocked| blocked.reason == CatalogReason::AdminsOnly)
    else {
        return Ok(false);
    };
    let pool = &app.store.app_pool;
    balance_wait::wait_for(pool, &row.account, &mut run, &blocked.error()).await?;
    app.save(&mut run).await?;
    balance_wait::remove(pool, row).await?;
    Ok(true)
}

/// Continues the run of `row` if it still waits for that and its person may still use the agent.
/// The run and the rights are read here first: a failed read is an error, which keeps the row,
/// while the Resume command answers it like a run that is gone.
async fn resume_waiting_run(app: &App, row: &Row, now: u64) -> anyhow::Result<Step> {
    let (scoped, run) = match waiting_run(app, row, now).await? {
        Ok(waiting) => waiting,
        Err(step) => return Ok(step),
    };
    if !may_continue(&scoped, row, &run).await? {
        return Ok(Step::Remove);
    }
    let request = balance_wait::request_id(u64::try_from(row.wait)?);
    let command = crate::command(
        State(scoped.clone()),
        Path((row.run_id.clone(), "resume".to_owned())),
        Json(json!({"client_request_id":request})),
    );
    match command.await {
        Ok(_) => Ok(Step::Resume),
        Err(error) => {
            // Its models may have been closed to the payer while it waited.
            if refusal_text(&error.1).is_some() && stop_closed(&scoped, row, run).await? {
                return Ok(Step::Remove);
            }
            // Refused after all, or anything else: tried again after a pause, not every minute.
            Err(anyhow::anyhow!("{}", neutral(&error.1)))
        }
    }
}
