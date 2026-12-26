//! The one sender of A2A call-backs (docs/outside-agents/protocols.md, section 8.2). It looks at
//! the asks themselves instead of listening for events, so it is right after a restart, too.
use crate::a2a_task::{room, task, Shown};
use crate::asks::read;
use crate::callbacks::{category, refusal, seconds, Post, Target};
use crate::callbacks_store::{self as store, Due, Outcome, CHECKED};
use crate::caller::{Caller, Refusal};
use crate::ChatPort;
use anyhow::{anyhow, Result};
use axum::http::StatusCode;
use serde_json::json;
use std::time::Duration;
use tokio::task::JoinSet;
use webagent_app_state::App;
use webagent_notifications::callbacks::{retry_at, Settings};

const EVERY: Duration = Duration::from_secs(2);
/// An ask that waits for the person is looked at in every fifth pass.
const WAITING: u64 = 5;
/// Asks looked at in one pass.
const PASS: i64 = 200;
/// Passes between two clean-ups: an hour.
const CLEAN: u64 = 1_800;
/// Deliveries under way at once.
const AT_ONCE: usize = 8;
const POST_TIME: Duration = Duration::from_secs(15);
const ANSWER: usize = 1_024;
/// For a whole attempt; shorter than the time after which it counts as cut off.
const ATTEMPT: Duration = Duration::from_secs(50);
/// How long a delivery waits while a switch keeps the connection paused, in seconds.
const PAUSED: i64 = 60;

/// Send call-backs until the app stops.
pub(crate) async fn run<P: ChatPort + 'static, N: Post + 'static>(
    app: App,
    chats: &'static P,
    net: &'static N,
    origin: fn() -> Option<String>,
) {
    let mut sending = JoinSet::new();
    let mut after = String::new();
    for pass in 0_u64.. {
        // Without a public address outside agents are off, and there is no link to give.
        if let Some(origin) = origin() {
            if let Err(error) = follow(&app, chats, &origin, &mut after, pass).await {
                tracing::warn!(%error, "Asks with a call-back not followed");
            }
            while sending.try_join_next().is_some() {}
            if let Err(error) = start(&app, chats, net, &origin, &mut sending).await {
                tracing::warn!(%error, "Call-backs of outside agents not sent");
            }
        }
        if pass % CLEAN == 0 {
            if let Err(error) = store::clean(&app.store.app_pool, seconds()).await {
                tracing::warn!(%error, "Old call-backs not removed");
            }
        }
        tokio::select! {
            () = app.stop.cancelled() => return,
            () = tokio::time::sleep(EVERY) => {}
        }
    }
}

/// Bring the live asks with a call-back up to date; what changed is staged with the change.
async fn follow<P: ChatPort>(
    app: &App,
    chats: &P,
    origin: &str,
    after: &mut String,
    pass: u64,
) -> Result<()> {
    let pool = &app.store.app_pool;
    let asks = store::followed(pool, after, pass % WAITING == 0, PASS).await?;
    // Behind a full page the next pass goes on; otherwise it begins anew.
    *after = match asks.last() {
        Some((ask, _)) if i64::try_from(asks.len())? == PASS => ask.clone(),
        _ => String::new(),
    };
    for (ask, connection) in asks {
        // One ask, or one account that does not open, holds up no other.
        if let Err(error) = follow_one(app, chats, origin, &ask, &connection).await {
            tracing::warn!(%error, "An ask with a call-back not followed");
        }
    }
    Ok(())
}

async fn follow_one<P: ChatPort>(
    app: &App,
    chats: &P,
    origin: &str,
    ask: &str,
    connection: &str,
) -> Result<()> {
    let pool = &app.store.app_pool;
    let Some(caller) = Caller::stored(app, origin.to_owned(), connection).await? else {
        return store::drop_connection(pool, connection).await;
    };
    match read(&caller.app, chats, &caller.connection, ask).await {
        Ok(Some(found)) => {
            // Told once for each request to the person, also for a second one while the state
            // stays the same.
            if let Some(waiting) = &found.waiting {
                let mut db = pool.acquire().await?;
                let event = format!("waiting:{}", waiting.id);
                store::stage(&mut db, ask, &event, seconds()).await?;
            }
        }
        Ok(None) => {}
        Err(error) => tracing::warn!(status = %error.0, "An ask with a call-back not read"),
    }
    Ok(())
}

/// Start what is due, as far as there is room.
async fn start<P: ChatPort + 'static, N: Post + 'static>(
    app: &App,
    chats: &'static P,
    net: &'static N,
    origin: &str,
    sending: &mut JoinSet<()>,
) -> Result<()> {
    let pool = &app.store.app_pool;
    store::requeue(pool, seconds()).await?;
    while sending.len() < AT_ONCE {
        let Some(due) = store::take(pool, seconds()).await? else {
            break;
        };
        let (app, origin) = (app.clone(), origin.to_owned());
        sending.spawn(async move {
            let attempt = tokio::time::timeout(ATTEMPT, deliver(&app, chats, net, origin, &due));
            let outcome = match attempt.await {
                Ok(Ok(outcome)) => outcome,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "A call-back of an outside agent failed");
                    again(&due, "app_error")
                }
                Err(_) => again(&due, "timeout"),
            };
            let pool = &app.store.app_pool;
            if let Err(error) = store::finish(pool, &due, outcome, seconds()).await {
                tracing::warn!(%error, "The outcome of a call-back not saved");
            }
        });
    }
    Ok(())
}

/// The next try of `due` after a failure of this kind, as long as there is one.
fn again(due: &Due, error: &'static str) -> Outcome {
    let attempt = u8::try_from(due.attempts).unwrap_or(u8::MAX);
    match retry_at(attempt, seconds(), &Settings::default()) {
        Some(at) => Outcome::Retry(at, error),
        None => Outcome::Failed(error),
    }
}

/// Why nothing may be sent for the connection now; `None` when it may.
async fn closed(caller: &Caller) -> Result<Option<Outcome>> {
    Ok(match caller.still_open().await {
        Ok(()) => None,
        Err(Refusal::SignIn(_)) => {
            store::drop_connection(&caller.app.store.app_pool, &caller.connection.id).await?;
            Some(Outcome::Cancelled)
        }
        Err(Refusal::Failed(error)) => {
            return Err(anyhow!("Connection not read: {}", error.0));
        }
        Err(_) => Some(Outcome::Later(seconds() + PAUSED)),
    })
}

async fn deliver<P: ChatPort, N: Post>(
    app: &App,
    chats: &P,
    net: &N,
    origin: String,
    due: &Due,
) -> Result<Outcome> {
    let pool = &app.store.app_pool;
    let found = store::of_ask(pool, &due.ask_id, Some(&due.callback_id)).await?;
    let Some(stored) = found.into_iter().next() else {
        return Ok(Outcome::Cancelled);
    };
    let Some(caller) = Caller::stored(app, origin, &stored.connection).await? else {
        store::drop_connection(pool, &stored.connection).await?;
        return Ok(Outcome::Cancelled);
    };
    if let Some(outcome) = closed(&caller).await? {
        return Ok(outcome);
    }
    let target = Target::unseal(&caller.app, &stored.sealed)?;
    // A domain can change hands, so its code is asked for again every day.
    if stored.checked_at <= seconds() - CHECKED {
        if let Err(category) = target.confirm(net).await? {
            return Ok(again(due, category));
        }
        store::set_checked(pool, &stored.connection, &stored.url_digest, seconds()).await?;
        if let Some(outcome) = closed(&caller).await? {
            return Ok(outcome);
        }
    }
    let ask = read(&caller.app, chats, &caller.connection, &due.ask_id)
        .await
        .map_err(|error| anyhow!("Ask not read: {}", error.0))?;
    // Reading may have seen a change, which is then told by itself.
    let Some(ask) = ask else {
        return Ok(Outcome::Cancelled);
    };
    if store::superseded(pool, due).await? {
        return Ok(Outcome::Cancelled);
    }
    let shown = Shown {
        history: false,
        artifacts: true,
    };
    let task = task(&caller, &ask, shown, &mut room()).await?;
    let body = serde_json::to_vec(&json!({"task":task}))?;
    let headers = target.headers(&due.webhook_id, seconds(), &body)?;
    let answer = match net
        .post(&target.url, headers, body, POST_TIME, ANSWER)
        .await
    {
        Ok(answer) => answer,
        Err(failure) => return Ok(again(due, category(failure))),
    };
    if answer.status == StatusCode::GONE.as_u16() {
        store::delete(pool, &due.ask_id, &due.callback_id).await?;
        return Ok(Outcome::Cancelled);
    }
    Ok(match refusal(answer.status) {
        None => Outcome::Delivered,
        // The newer one tells more.
        Some(_) if store::superseded(pool, due).await? => Outcome::Cancelled,
        Some(category) => again(due, category),
    })
}
