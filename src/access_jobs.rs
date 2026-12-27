//! Access background jobs that still need root code: the periodic tier-end pass, which also resumes
//! limited runs through the chat command handler and runs the guest and hidden-session expiry passes (root split AA1
//! moved the rest of the access handlers into `webagent-app-access`).
use crate::*;
use webagent_models::catalog_switch::refusal_text;

/// Return accounts whose tier has ended to Free, deliver owner alerts, resume limited runs and
/// expire guests, every minute until the API stops. Each pass reads only the `account_due` rows
/// that are due, never every account.
pub(crate) async fn tier_end_service(app: App) {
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
                        // The agent owner's catalog switch: another try changes nothing until the
                        // owner acts, so the run says why and waits for a person's Resume.
                        Err(error) if refusal_text(&error.1).is_some() => {
                            let mut run = run;
                            run["status"] = json!("stopped");
                            run["error"] = json!(error.1);
                            if let Err(error) = scoped.save(&mut run).await {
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
