//! The connection to the private billing service (docs/billing.md; protocol 2, whose lines and
//! field checks are in `webagent_access::billing`). Unix server builds only.
//!
//! The service owns a socket file and listens; the API process connects to it while
//! `config/access/billing.json` names one. Tier changes, usage and links leave on it; switches,
//! grants, summaries, notices and alerts arrive. All that model calls depend on is stored in
//! `app.db`, so nothing here can hold up a call. Without a path nothing here does anything.
mod admin_routes;
mod incoming;
mod owner_routes;
mod session;
mod tiers;
mod usage;
mod wire;

pub use admin_routes::{admin_router, check_publication};
pub use owner_routes::{router, summary};
pub use wire::{Group, Unanswered, Wire};

use crate::access::billing::Config;
use crate::access::billing_link::{Situation, State};
use crate::access::billing_store as stored;
use crate::App;
use anyhow::Result;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// How often what the connection does by itself happens.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    /// The settings file is looked at.
    pub follow: Duration,
    /// New calls, waiting tier changes and the clock are looked at.
    pub look: Duration,
    /// Calls that stay unread are announced again.
    pub repeat: Duration,
    /// The first and the longest wait before something is tried again; it doubles in between.
    pub retry: (Duration, Duration),
    /// The account list is sent again after billing refused one.
    pub refused_list: Duration,
    /// The next greeting after one between two versions of the protocol.
    pub other_version: Duration,
    /// Billing may take this long to start charging: it asks the payment provider first.
    pub start: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            follow: Duration::from_secs(1),
            look: Duration::from_secs(5),
            repeat: Duration::from_secs(60),
            retry: (Duration::from_secs(1), Duration::from_secs(60)),
            refused_list: Duration::from_secs(3_600),
            other_version: Duration::from_secs(60),
            start: Duration::from_secs(60),
        }
    }
}

/// Waits that double from the first to the longest.
pub(crate) struct Backoff {
    range: (Duration, Duration),
    next: Duration,
}

impl Backoff {
    pub(crate) fn new(range: (Duration, Duration)) -> Self {
        Self {
            range,
            next: range.0,
        }
    }
    pub(crate) fn wait(&mut self) -> Duration {
        let now = self.next;
        self.next = (now * 2).min(self.range.1);
        now
    }
    pub(crate) fn reset(&mut self) {
        self.next = self.range.0;
    }
}

/// What this process knows about billing beyond `app.db`: the settings it follows and the open
/// connection. One for each installation, found by its data folder.
#[derive(Default)]
pub struct Hub {
    settings: Mutex<Option<Config>>,
    wire: Mutex<Option<Arc<Wire>>>,
    pace: Mutex<Pace>,
    #[cfg(feature = "test-support")]
    clock: Mutex<Option<i64>>,
}

fn held<T>(lock: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    lock.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Hub {
    /// The one of `app`'s installation.
    pub fn of(app: &App) -> Arc<Self> {
        static HUBS: OnceLock<Mutex<HashMap<PathBuf, Arc<Hub>>>> = OnceLock::new();
        held(HUBS.get_or_init(Default::default))
            .entry(app.store.root.to_path_buf())
            .or_default()
            .clone()
    }
    /// Whether the settings name a service.
    pub fn configured(&self) -> bool {
        held(&self.settings)
            .as_ref()
            .is_some_and(|settings| settings.socket_path.is_some())
    }
    /// The connection, once its greeting was accepted and until it ends.
    pub fn wire(&self) -> Option<Arc<Wire>> {
        held(&self.wire).clone()
    }
    pub(crate) fn pace(&self) -> Pace {
        *held(&self.pace)
    }
    /// Unix seconds.
    pub(crate) fn now(&self) -> i64 {
        #[cfg(feature = "test-support")]
        if let Some(now) = *held(&self.clock) {
            return now;
        }
        i64::try_from(crate::now()).unwrap_or(i64::MAX)
    }
    /// Runs this installation's connection at another pace.
    #[cfg(feature = "test-support")]
    pub fn set_pace(&self, pace: Pace) {
        *held(&self.pace) = pace;
    }
    /// Lets the connection read `now` as the time; `None`: the real one.
    #[cfg(feature = "test-support")]
    pub fn set_clock(&self, now: Option<i64>) {
        *held(&self.clock) = now;
    }
}

/// What the parts of one installation's connection share.
#[derive(Clone)]
pub(crate) struct Context {
    pub app: App,
    pub hub: Arc<Hub>,
    /// Names this program to billing.
    pub version: String,
}

impl Context {
    pub(crate) fn pool(&self) -> &sqlx::SqlitePool {
        &self.app.store.app_pool
    }
    /// The database that holds the account records and, with them, the tier changes.
    pub(crate) fn accounts(&self) -> &sqlx::SqlitePool {
        &self.app.store.accounts_pool
    }
    pub(crate) fn now(&self) -> i64 {
        self.hub.now()
    }

    /// Tells administrators something about the connection itself, once for each `subject`.
    pub(crate) async fn alert(&self, kind: &str, subject: &str, severity: &str, text: &str) {
        let raised = async {
            let mut tx = self.pool().begin_with("BEGIN IMMEDIATE").await?;
            self.alert_in(&mut tx, kind, subject, severity, text)
                .await?;
            anyhow::Ok(tx.commit().await?)
        };
        if let Err(error) = raised.await {
            tracing::warn!(kind, %error, "Billing alert not stored");
        }
    }
    async fn alert_in(
        &self,
        db: &mut sqlx::SqliteConnection,
        kind: &str,
        subject: &str,
        severity: &str,
        text: &str,
    ) -> Result<()> {
        let reference = format!("app:{kind}:{subject}");
        if stored::reference(db, &reference, "").await? != stored::Reference::New {
            return Ok(());
        }
        webagent_notifications::alerts::insert(db, kind, severity, text, self.now()).await?;
        stored::handled(db, &reference, kind, "", "", self.now()).await
    }
    /// The UTC day, as the subject of an alert that is raised once a day.
    pub(crate) fn day(&self) -> String {
        self.now().div_euclid(86_400).to_string()
    }
}

/// Keeps the connection while the API runs, and finishes in order when it stops. `version`
/// names this program in billing's log.
pub async fn service(app: App, version: String) {
    keep(app, version, || {
        use webagent_configuration::{live, paths};
        // Only the live file: the copy packed into a release says "switched off".
        live::parsed_from(
            &[paths::checkout()],
            crate::access::billing::LIVE,
            crate::access::billing::LIVE_BYTES,
            Config::parse,
        )
    })
    .await;
}

/// [`service`] with the reader of its settings.
pub async fn keep(app: App, version: String, read: impl Fn() -> Result<Config>) {
    let hub = Hub::of(&app);
    let context = Context { app, hub, version };
    // Before the settings are taken over, so a restart during an outage keeps its beginning.
    while let Err(error) = stored::lost(context.pool(), context.now()).await {
        tracing::warn!(%error, "Billing's state not stored");
        if !pause(&context, context.hub.pace().retry.0).await {
            return;
        }
    }
    let (settings, followed) = watch::channel(None);
    tokio::join!(
        follow(&context, read, &settings),
        connect(&context, followed.clone()),
        watch_progress(&context, followed),
    );
}

/// Waits `time`; false: the API stops.
async fn pause(context: &Context, time: Duration) -> bool {
    tokio::select! {
        () = context.app.stop.cancelled() => false,
        () = tokio::time::sleep(time) => true,
    }
}

/// Follows the live settings. A file that is missing or cannot be read changes nothing: that is
/// a fault, not the decision to switch billing off.
async fn follow(
    context: &Context,
    read: impl Fn() -> Result<Config>,
    settings: &watch::Sender<Option<Config>>,
) {
    let mut unreadable = false;
    loop {
        match read() {
            Ok(new) => {
                unreadable = false;
                if settings.borrow().as_ref() != Some(&new) {
                    match stored::follow(context.pool(), &new, context.now()).await {
                        Ok(()) => {
                            *held(&context.hub.settings) = Some(new.clone());
                            settings.send_replace(Some(new));
                        }
                        Err(error) => tracing::warn!(%error, "Billing settings not taken over"),
                    }
                }
            }
            Err(error) if !unreadable => {
                unreadable = true;
                tracing::warn!(%error, "Billing settings cannot be read; the last ones stay");
            }
            Err(_) => {}
        }
        if !pause(context, context.hub.pace().follow).await {
            return;
        }
    }
}

/// Where and how to connect; another one ends the connection.
fn target(settings: &Option<Config>) -> Option<(String, u32, Duration)> {
    let settings = settings.as_ref()?;
    Some((
        settings.socket_path.clone()?,
        settings.service_uid?,
        Duration::from_secs(settings.request_timeout_seconds),
    ))
}

/// One connection after the other, while the settings name a service.
async fn connect(context: &Context, mut settings: watch::Receiver<Option<Config>>) {
    let pace = context.hub.pace();
    let mut backoff = Backoff::new(pace.retry);
    let mut prepared = false;
    while !context.app.stop.is_cancelled() {
        let wanted = target(&settings.borrow_and_update());
        let Some((path, uid, timeout)) = wanted.clone() else {
            tokio::select! {
                () = context.app.stop.cancelled() => {}
                _ = settings.changed() => {}
            }
            continue;
        };
        let stop = context.app.stop.child_token();
        let began = Instant::now();
        let end = {
            let session = session::run(context, &path, uid, timeout, &stop, &mut prepared);
            tokio::pin!(session);
            loop {
                tokio::select! {
                    end = &mut session => break end,
                    // Ends in order: the session is not dropped but asked to stop.
                    Ok(()) = settings.changed() => {
                        if target(&settings.borrow_and_update()) != wanted {
                            stop.cancel();
                        }
                    }
                }
            }
        };
        while let Err(error) = stored::lost(context.pool(), context.now()).await {
            tracing::warn!(%error, "Billing's state not stored");
            if !pause(context, pace.retry.0).await {
                return;
            }
        }
        if stop.is_cancelled() {
            backoff.reset();
            continue;
        }
        if began.elapsed() >= pace.retry.1 {
            backoff.reset();
        }
        let wait = match end {
            session::End::OtherVersion => {
                tracing::warn!("Billing speaks another version of the protocol");
                context
                    .alert(
                        "billing_protocol",
                        &context.day(),
                        "critical",
                        "The app and the billing program speak different versions.",
                    )
                    .await;
                pace.other_version
            }
            session::End::Closed(reason) => {
                tracing::warn!(%reason, "No connection to billing");
                backoff.wait()
            }
        };
        tokio::select! {
            () = context.app.stop.cancelled() => {}
            () = tokio::time::sleep(wait) => {}
            _ = settings.changed() => {}
        }
    }
}

/// Tells administrators once when billing has made no progress for the set time, connected or
/// not (`billing_link::Link::clock_start`).
async fn watch_progress(context: &Context, settings: watch::Receiver<Option<Config>>) {
    while pause(context, context.hub.pace().look).await {
        // Switched off, as everywhere without billing: nothing is read.
        let off = settings
            .borrow()
            .as_ref()
            .is_some_and(|settings| settings.socket_path.is_none());
        if off {
            continue;
        }
        if let Err(error) = look_at_progress(context).await {
            tracing::warn!(%error, "Billing's progress not checked");
        }
    }
}

async fn look_at_progress(context: &Context) -> Result<()> {
    let standing = stored::standing(context.pool()).await?;
    if standing.link.situation() != Situation::On {
        return Ok(());
    }
    let now = context.now();
    let late = stored::clock_start(context.pool(), &standing)
        .await?
        .is_some_and(|start| now.saturating_sub(start) >= standing.alert_after * 60);
    if late == standing.alerted {
        return Ok(());
    }
    let mut tx = context.pool().begin_with("BEGIN IMMEDIATE").await?;
    stored::set_alerted(&mut tx, late).await?;
    if late {
        let mut text = format!(
            "Billing has not responded for {} minutes.",
            standing.alert_after
        );
        if standing.link.state != Some(State::Waiting) {
            text.push_str(&format!(
                " Catalog models pause after {} minutes.",
                standing.link.pause_after
            ));
        }
        let kind = "billing_unreachable";
        context
            .alert_in(&mut tx, kind, &now.to_string(), "critical", &text)
            .await?;
    }
    Ok(tx.commit().await?)
}

/// Waits until `at`, but not longer than the connection lasts.
pub(crate) async fn until(at: Instant, closed: &CancellationToken) {
    tokio::select! {
        () = closed.cancelled() => {}
        () = tokio::time::sleep_until(at) => {}
    }
}
