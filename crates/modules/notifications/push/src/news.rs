//! Writes the Notifications page's entries about what agents did (docs/agent-notifications.md):
//! one task takes the rows the relay added (`webagent_notifications::agent_news`), decides with the
//! sender's own rules what each run means, and stores its type with the sealed title and text.
//! Unlike a notification on a device an entry does not wait for the person to look away: what they
//! saw in the chat is stored as read.
use crate::sender::{
    balance_sentence, chat_facts, completed_facts, continues, single, still_true, unlisted,
    ChatFacts,
};
use anyhow::Result;
use serde_json::json;
use std::time::Duration;
use webagent_access::{Principal, Role};
use webagent_accounts_host::AccountsStore;
use webagent_app_state::App;
use webagent_models::catalog_switch::{payer_reader, Reader};
use webagent_notifications::agent_news::{self, Waiting, READ_AFTER};
use webagent_notifications::choices::{self, FAILED, FINISHED, HELP, NEEDS, RESUMED, SCHEDULED};
use webagent_notifications::help_alerts;
use webagent_notifications::push::decide::{self, Completed, Outcome};
use webagent_notifications::push::events::{limit_group, Kind};
use webagent_notifications::push::jobs::{self, Job};
use webagent_notifications::push::{help, presence, Settings};
use webagent_store_host::store::StoreExt;
use webagent_store_host::Store;

/// Seconds between looks at the rows without a wake signal.
const LOOK_EVERY: u64 = 60;
/// Seconds before a row the database was too busy for is tried again.
const BUSY_AGAIN: i64 = 30;
/// Most requests for a person one look brings back.
const REQUESTS: i64 = 20;
/// Longest title and text kept, in characters.
const TITLE_MAX: usize = 120;
const TEXT_MAX: usize = 400;

/// The person's type of an event.
pub(crate) fn type_of(kind: Kind, outcome: Option<Outcome>) -> &'static str {
    match (kind, outcome) {
        (Kind::Approval | Kind::Decision, _) | (_, Some(Outcome::Question)) => NEEDS,
        (Kind::Help, _) => HELP,
        (Kind::Stopped | Kind::Limited, _) | (_, Some(Outcome::CouldNot { .. })) => FAILED,
        (Kind::Resumed, _) => RESUMED,
        (_, Some(Outcome::Scheduled { .. })) => SCHEDULED,
        (Kind::Completed, _) => FINISHED,
        (Kind::ModelProblem, _) => choices::MODEL,
        // A reminder has the type of its entry; no event of a run is one.
        (Kind::Message | Kind::Reminder, _) => choices::MESSAGE,
    }
}

/// What a row turned out to be.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum News {
    Drop,
    Later(i64),
    Show(Shown),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Shown {
    kind: &'static str,
    severity: &'static str,
    agent: String,
    title: String,
    text: String,
    read_at: Option<i64>,
}

pub(crate) async fn serve(app: App) {
    let mut woken = jobs::woken();
    let pool = &app.store.0.core.app_pool;
    while !app.stop.is_cancelled() {
        loop {
            let now = now();
            if remind(&app.store, now).await.is_err() {
                tracing::warn!("agent news: the due reminders could not be brought");
            }
            match agent_news::take(pool, now).await {
                Ok(Some(row)) => {
                    if settle(&app.store, &row, now).await.is_err() {
                        tracing::warn!("agent news: an entry could not be recorded");
                    }
                }
                Ok(None) => break,
                Err(_) => {
                    tracing::warn!("agent news: the waiting entries could not be read");
                    break;
                }
            }
        }
        let entry = agent_news::next_due(pool).await.ok().flatten();
        let request = help_alerts::next_back(pool).await.ok().flatten();
        let next = entry
            .into_iter()
            .chain(request)
            .min()
            .map_or(LOOK_EVERY, |due| {
                u64::try_from(due - now()).unwrap_or(1).clamp(1, LOOK_EVERY)
            });
        tokio::select! {
            () = app.stop.cancelled() => break,
            _ = woken.changed() => {},
            () = tokio::time::sleep(Duration::from_secs(next)) => {},
        }
    }
}

/// The minute of `person`'s day at `now`, in the time zone of their account.
pub(crate) async fn minute(
    storage: &webagent_storage_host::StorageStore,
    person: &str,
    now: i64,
) -> Result<u16> {
    let profile = storage.user_profile(person).await?;
    let zone = profile
        .as_ref()
        .and_then(|profile| profile["time_zone"].as_str());
    Ok(webagent_accounts::minute_of_day(zone.unwrap_or(""), now))
}

/// Brings the reminders that are due. One about something that is answered meanwhile never comes.
pub(crate) async fn remind(store: &Store, now: i64) -> Result<()> {
    let pool = &store.0.core.app_pool;
    for (kind, row) in agent_news::due_reminders(pool, now).await? {
        match stands(store, &kind, &row).await {
            Ok(true) => agent_news::bring_back(pool, &row, now).await?,
            Ok(false) => agent_news::move_reminder(pool, row.id, None).await?,
            // Busy is not decided.
            Err(_) => agent_news::move_reminder(pool, row.id, Some(now + BUSY_AGAIN)).await?,
        }
    }
    for alert in help_alerts::due_back(pool, now, REQUESTS).await? {
        help::bring_back(pool, &alert, now).await?;
    }
    Ok(())
}

/// Whether the person can still see the chat of an entry and, when it waits for them, nobody
/// answered since.
async fn stands(store: &Store, kind: &str, row: &Waiting) -> Result<bool> {
    let job = job(row);
    let Some(facts) = chat_facts(store, &job, &row.session_id, &row.owner).await? else {
        return Ok(false);
    };
    let Some(event) = Kind::parse(&row.kind).filter(|_| kind == NEEDS) else {
        return Ok(true);
    };
    Ok(if event.needs_you() {
        still_true(event, &facts.run, &row.owner, &row.event_id)
    } else {
        facts.own_messages.iter().all(|at| *at <= row.event_at)
    })
}

fn now() -> i64 {
    i64::try_from(webagent_host_core::now()).unwrap_or(i64::MAX)
}

/// Decides one taken row and records the decision.
pub(crate) async fn settle(store: &Store, row: &Waiting, now: i64) -> Result<()> {
    let pool = &store.0.core.app_pool;
    // Busy is not decided: the database or an account was not reachable just now.
    let news = decide_row(store, row, now)
        .await
        .unwrap_or(News::Later(now + BUSY_AGAIN));
    match news {
        News::Drop => agent_news::drop_row(pool, row).await,
        News::Later(due) => agent_news::later(pool, row, due).await,
        News::Show(shown) => {
            let body = store.0.core.seal(&json!({
                "title": shown.title, "text": shown.text, "severity": shown.severity,
            }))?;
            agent_news::show(pool, row, shown.kind, &shown.agent, &body, shown.read_at).await
        }
    }
}

/// The sender's checks that are about the person, the chat and the run, not about a device.
pub(crate) async fn decide_row(store: &Store, row: &Waiting, now: i64) -> Result<News> {
    let Some(kind) = Kind::parse(&row.kind) else {
        return Ok(News::Drop);
    };
    let account = store.0.account_by_id(&row.person).await?;
    let member = account
        .as_ref()
        .and_then(|account| Principal::from_account(account).ok())
        .is_some_and(|principal| principal.active() && principal.role != Role::Guest);
    if !member {
        return Ok(News::Drop);
    }
    let job = job(row);
    let Some(facts) = chat_facts(store, &job, &row.session_id, &row.owner).await? else {
        return Ok(News::Drop);
    };
    if unlisted(&facts.session)
        || !still_true(kind, &facts.run, &row.owner, &row.event_id)
        || (!kind.needs_you() && facts.own_messages.iter().any(|at| *at > row.event_at))
    {
        return Ok(News::Drop);
    }
    let outcome = if kind == Kind::Completed {
        match decide::completed(&completed_facts(&job, &facts, now, &Settings::live())) {
            Completed::Drop(_) => return Ok(News::Drop),
            Completed::Wait(seconds) => return Ok(News::Later(now + seconds)),
            Completed::Send(outcome) => Some(outcome),
        }
    } else {
        None
    };
    let news = type_of(kind, outcome);
    let agent = facts.session["agent_id"]
        .as_str()
        .unwrap_or("shared_default")
        .to_owned();
    let (choices, _) = choices::read(&store.0.core.app_pool, &row.person).await?;
    if !choices.page(news, Some(&agent)) {
        return Ok(News::Drop);
    }
    let text = match kind {
        Kind::Limited | Kind::Resumed => waiting_text(store, row, kind, &facts).await?,
        _ => single(&job, kind, outcome, false, &facts).body,
    };
    Ok(News::Show(Shown {
        kind: news,
        severity: severity(kind, news, &facts),
        agent,
        title: facts.title.chars().take(TITLE_MAX).collect(),
        text: text.chars().take(TEXT_MAX).collect(),
        read_at: presence::last_look(&row.person, &row.session_id, now)
            .filter(|look| *look >= row.event_at + READ_AFTER),
    }))
}

fn severity(kind: Kind, news: &str, facts: &ChatFacts) -> &'static str {
    match (kind, news) {
        (Kind::Stopped, _) if facts.run["status"] == "failed" => "critical",
        (_, NEEDS | FAILED) => "warning",
        _ => "info",
    }
}

/// One chat that waits for a limit or a balance, or goes on after it.
async fn waiting_text(
    store: &Store,
    row: &Waiting,
    kind: Kind,
    facts: &ChatFacts,
) -> Result<String> {
    let group = limit_group(&row.event_id);
    if kind == Kind::Resumed {
        return Ok(decide::went_on(group == "limit").to_owned());
    }
    if group == "limit" {
        let daily = facts.run["error"]
            .as_str()
            .is_some_and(|error| error.starts_with("Daily usage limit reached"));
        return Ok(decide::paused(daily, continues(&facts.run, &row.owner)));
    }
    let reader = if group == "balance-owner" {
        payer_reader(&store.access_repository(), &row.person).await?
    } else {
        Reader::Other
    };
    Ok(balance_sentence(&facts.run, reader).to_owned())
}

/// The row as the sender's shared functions take it; no device is involved.
fn job(row: &Waiting) -> Job {
    Job {
        id: row.id,
        device_id: String::new(),
        service: String::new(),
        event_id: row.event_id.clone(),
        kind: row.kind.clone(),
        urgent: false,
        place: String::new(),
        person: row.person.clone(),
        owner_user: Some(row.owner.clone()),
        session_id: Some(row.session_id.clone()),
        run_id: row.run_id.clone(),
        target: None,
        outage: None,
        event_at: row.event_at,
        expires_at: i64::MAX,
        due_at: 0,
        attempts: 0,
    }
}

#[cfg(test)]
#[path = "news_tests.rs"]
pub(crate) mod tests;
