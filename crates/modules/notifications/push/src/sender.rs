//! The sender (`docs/push-notifications-implementation.md`, "The sender"): one task per push service, each with
//! its own wake signal and up to four sends at once, plus the hourly clean-up. Every job is
//! checked again just before it is posted, nothing cached: the device, the audience, the
//! account, the sign-in, the server key, the person's access to the chat, whether the event is
//! still true, whether they answered, dismissed or saw it, the switches and the hourly limit.
//! Only then are the chat title and the first line read from the encrypted chat, encrypted
//! for that one device and posted; the text is stored nowhere. A request for staff goes to people
//! who are not in the chat, so it has checks of its own ([`help_step`]) and says nothing from it.
//!
//! Logs name the device, the service and the status only, never an address or a text.
use crate::address::Subscription;
use crate::device_name::device_name;
use crate::keys::{self, ServerKey};
use crate::send::{self, Message, Refused};
use anyhow::Result;
use serde_json::{json, Value};
use sqlx::Row;
use std::collections::HashSet;
use std::ops::ControlFlow;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::task::JoinSet;
use webagent_access::Principal;
use webagent_accounts_host::group_accounts::GroupAccounts;
use webagent_accounts_host::AccountsStore;
use webagent_app_state::App;
use webagent_chat_host_storage::help_alerts;
use webagent_host_core::StoreCore;
use webagent_models::catalog_switch::{
    self, payer_reader, stored_reason, CatalogReason, Reader, Stage,
};
use webagent_notifications::agent_news;
use webagent_notifications::choices::{self, Choices, FAILED, FINISHED};
use webagent_notifications::push::decide::{self, Completed, Outcome, Started, Switch, Text, Wait};
use webagent_notifications::push::events::{limit_group, run_event, Kind};
use webagent_notifications::push::help;
use webagent_notifications::push::jobs::{self, Job};
use webagent_notifications::push::message;
use webagent_notifications::push::store::{self, Device};
use webagent_notifications::push::{presence, Audience, End, Settings};
use webagent_notifications_host_storage::UserNotices;
use webagent_storage_host::StorageStore;
use webagent_store_host::store::StoreExt;
use webagent_store_host::Store;

/// The push services, one sending task each.
const SERVICES: [&str; 4] = ["google", "mozilla", "apple", "microsoft"];
/// Sends one service task runs at once.
const AT_ONCE: usize = 4;
/// Seconds between looks at the queue without a wake signal.
const LOOK_EVERY: u64 = 60;
/// Seconds before a job the database was too busy for is tried again.
const BUSY_AGAIN: i64 = 30;
/// Waits after a failed post: 1, 5, 15 and 30 minutes, then hourly.
const BACKOFF: [i64; 5] = [60, 300, 900, 1800, 3600];
/// Notifications per device and hour, and Needs you per device and hour.
const PER_HOUR: i64 = 30;
const NEEDS_PER_HOUR: i64 = 60;
/// Newest chat rows read for the first line and the person's own messages.
const ROWS: i64 = 20;
/// What the 30th notification of an hour adds.
const MORE: &str = "More news is in the app.";

fn now() -> i64 {
    i64::try_from(webagent_host_core::now()).unwrap_or(i64::MAX)
}

/// Start the four service tasks, the one that writes the Notifications page's entries and the
/// hourly clean-up, beside the mail service.
pub fn start(app: &App) {
    for service in SERVICES {
        tokio::spawn(serve(app.clone(), service));
    }
    tokio::spawn(crate::news::serve(app.clone()));
    tokio::spawn(clean_up(app.clone()));
}

/// A service's run of failures: after failures of three different jobs in a row it pauses for
/// 1, 5, then 15 minutes at a time; paused jobs use up no attempts.
#[derive(Default)]
struct Health {
    failed_jobs: Vec<i64>,
    pauses: usize,
    paused_until: i64,
}

impl Health {
    fn failed(&mut self, job: i64, now: i64) {
        if !self.failed_jobs.contains(&job) {
            self.failed_jobs.push(job);
        }
        if self.failed_jobs.len() >= 3 {
            let pause = [60, 300, 900][self.pauses.min(2)];
            self.paused_until = now + pause;
            self.pauses += 1;
            self.failed_jobs.clear();
        }
    }

    fn delivered(&mut self) {
        self.failed_jobs.clear();
        self.pauses = 0;
    }
}

/// The groups (device, kind and place of a grouped continued or limit job) being handled now.
type Busy = Arc<Mutex<HashSet<Group>>>;
type Group = (String, String, String);

/// One handler per group at a time: two handlers of one group would each take the other's
/// job into their group and neither could claim its own.
struct Slot {
    busy: Busy,
    group: Option<Group>,
}

impl Slot {
    /// A slot for `job`, or none while its group is being handled.
    fn take(busy: &Busy, job: &Job) -> Option<Self> {
        let grouped = matches!(job.event_kind(), Some(Kind::Limited | Kind::Resumed));
        let group = grouped.then(|| (job.device_id.clone(), job.kind.clone(), job.place.clone()));
        if let Some(group) = &group {
            let mut held = busy
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !held.insert(group.clone()) {
                return None;
            }
        }
        Some(Self {
            busy: busy.clone(),
            group,
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(group) = self.group.take() {
            self.busy
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&group);
        }
    }
}

async fn serve(app: App, service: &'static str) {
    let mut woken = jobs::woken();
    let health = Arc::new(Mutex::new(Health::default()));
    let busy: Busy = Arc::default();
    let mut running = JoinSet::new();
    loop {
        if app.stop.is_cancelled() {
            break;
        }
        let paused = health
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .paused_until;
        if paused <= now() {
            loop {
                while running.len() >= AT_ONCE {
                    running.join_next().await;
                }
                match jobs::take(&app.store.core.app_pool, service, now()).await {
                    Ok(Some(job)) => {
                        // A grouped job whose group is being handled stays leased: that
                        // handler takes it, or it comes up again when the lease ends.
                        let Some(slot) = Slot::take(&busy, &job) else {
                            continue;
                        };
                        let (app, health) = (app.clone(), health.clone());
                        running.spawn(async move {
                            handle(&app, job, &health).await;
                            drop(slot);
                        });
                    }
                    Ok(None) => break,
                    Err(_) => {
                        tracing::warn!(service, "push: the queue could not be read");
                        break;
                    }
                }
            }
        }
        let next = jobs::next_due(&app.store.core.app_pool, service)
            .await
            .ok()
            .flatten()
            .map_or(LOOK_EVERY, |due| {
                u64::try_from(due.max(paused) - now())
                    .unwrap_or(1)
                    .clamp(1, LOOK_EVERY)
            });
        tokio::select! {
            () = app.stop.cancelled() => break,
            _ = woken.changed() => {},
            () = tokio::time::sleep(Duration::from_secs(next)) => {},
        }
    }
}

/// What the checks decided for one job.
enum Step {
    /// Dropped with this result word.
    Drop(&'static str),
    /// Looked at again at this time.
    Later(i64),
    /// Goes out with this message.
    Send(Outgoing),
}

/// A message ready to post, with the jobs it ends (more than one when grouped).
pub(crate) struct Outgoing {
    pub(crate) title: String,
    pub(crate) body: String,
    chat: Option<String>,
    /// The app page a tap opens when it is about no chat.
    page: Option<String>,
    place: String,
    silent: bool,
    group: Vec<Job>,
    /// The buttons and what they answer ([`Message::buttons`], [`Message::asks`]).
    pub(crate) buttons: Vec<&'static str>,
    pub(crate) asks: Value,
}

async fn handle(app: &App, mut job: Job, health: &Mutex<Health>) {
    let pool = &app.store.core.app_pool;
    let step = match decide_job(app, &mut job).await {
        Ok(step) => step,
        // Busy is not refused: the database or an account was not reachable just now.
        Err(_) => Step::Later(now() + BUSY_AGAIN),
    };
    let result = match step {
        Step::Drop(word) => jobs::settle(pool, &job, false, word, now()).await,
        Step::Later(due) => jobs::later(pool, &job, due, now()).await,
        Step::Send(outgoing) => post(app, &mut job, outgoing, health).await,
    };
    if result.is_err() {
        tracing::warn!(device = %job.device_id, "push: a job could not be recorded");
    }
}

/// The device row, its subscription and the server key, for any send to it.
async fn device(core: &StoreCore, id: &str) -> Result<Option<Device>> {
    let mut conn = core.app_pool.acquire().await?;
    store::get(&mut conn, id).await
}

/// What becomes of a queued message about a device, as its result word (`send` when it goes out).
#[cfg(test)]
pub(crate) async fn device_job(storage: &StorageStore, job: &Job, now: i64) -> &'static str {
    match about_device(storage, job, now).await {
        Ok(ControlFlow::Break(Step::Drop(word))) => word,
        Ok(ControlFlow::Break(Step::Send(_))) => "send",
        _ => "other",
    }
}

/// Whether the sign-in record `key` of `user` exists, in whichever group the person is.
async fn signed_in(storage: &StorageStore, user: &str, key: &str) -> Result<bool> {
    let accounts = GroupAccounts::of_user(storage, user).await?;
    accounts.repository().sign_in_exists(key).await
}

/// Ends `device` when its sign-in was deleted before its end. Whether it was.
pub(crate) async fn ended_with_sign_in(
    storage: &StorageStore,
    device: &Device,
    now: i64,
) -> Result<bool> {
    let gone = device.on
        && device.auth_expires > now
        && !signed_in(storage, &device.user_id, &device.auth_key).await?;
    if gone {
        end_device(storage, device, End::Revoked, now).await?;
    }
    Ok(gone)
}

/// The device and event kind of a job that tells about an event. A message about the device itself
/// is decided here: it goes to the device whether or not that is still on.
async fn about_device(
    storage: &StorageStore,
    job: &Job,
    now: i64,
) -> Result<ControlFlow<Step, (Device, Kind)>> {
    let Some(device) = device(&storage.core, &job.device_id).await? else {
        return Ok(ControlFlow::Break(Step::Drop("device")));
    };
    if let Some(kind) = job.event_kind() {
        return Ok(ControlFlow::Continue((device, kind)));
    }
    // The last call asks to keep a device, so its sign-in must still be there.
    if job.kind == jobs::LAST_CALL && ended_with_sign_in(storage, &device, now).await? {
        return Ok(ControlFlow::Break(Step::Drop("signed_out")));
    }
    Ok(ControlFlow::Break(device_step(job, &device, now)))
}

/// Checks 1 to 13, in order, fresh for this send.
async fn decide_job(app: &App, job: &mut Job) -> Result<Step> {
    let storage: &StorageStore = &app.store.0;
    let core: &StoreCore = &storage.core;
    let now = now();
    let (device, kind) = match about_device(storage, job, now).await? {
        ControlFlow::Break(step) => return Ok(step),
        ControlFlow::Continue(event) => event,
    };
    // 1 to 5, decided by `gate` over facts read fresh for this send.
    let account = storage.account_by_id(&job.person).await?;
    let signed_in = signed_in(storage, &device.user_id, &device.auth_key).await?;
    let key = keys::current(&core.app_pool, core).await?;
    let facts = Gate {
        device: &device,
        person: &job.person,
        account: account.as_ref(),
        audience: Settings::live().audience,
        for_staff: kind == Kind::Help,
        origin: crate::public_origin().is_some(),
        expires_at: job.expires_at,
        signed_in,
        key_id: key.id(),
        now,
    };
    if let Some(refusal) = gate(&facts) {
        if let Some(end) = refusal.end {
            end_device(storage, &device, end, now).await?;
        }
        return Ok(Step::Drop(refusal.word));
    }
    if kind == Kind::Help {
        // Outside the audience the page has no switches, only the device itself.
        let staff_only = !account
            .as_ref()
            .and_then(|account| Principal::from_account(account).ok())
            .is_some_and(|principal| facts.audience.admits(principal.administrator()));
        return help_step(storage, job, &device, staff_only, now).await;
    }
    if kind == Kind::Reminder {
        return reminder_step(app, job, &device).await;
    }
    if kind == Kind::ModelProblem {
        return model_step(app, storage, job, &device, now).await;
    }
    if kind == Kind::Message {
        let administrator = account
            .as_ref()
            .and_then(|account| Principal::from_account(account).ok())
            .is_some_and(|principal| principal.administrator());
        return message_step(storage, job, &device, administrator, now).await;
    }
    let (Some(chat), Some(owner)) = (job.session_id.clone(), job.owner_user.clone()) else {
        return Ok(Step::Drop("handled"));
    };
    // 6: the person may still see this chat as its owner or a participant.
    let Some(facts) = chat_facts(&app.store, job, &chat, &owner).await? else {
        return Ok(Step::Drop("no_access"));
    };
    // A chat left out of the chat list (`designer_hidden`, UNLISTED) never notifies.
    if unlisted(&facts.session) {
        return Ok(Step::Drop("unlisted"));
    }
    // 7: the event is still true.
    if !still_true(kind, &facts.run, &owner, &job.event_id) {
        return Ok(Step::Drop("handled"));
    }
    // 8: the person has not written in this chat since (not for approvals and decisions).
    if !kind.needs_you() && facts.own_messages.iter().any(|at| *at > job.event_at) {
        return Ok(Step::Drop("answered"));
    }
    // 9: the person has not dismissed this run's mark in the chat list.
    if facts.session["flag_run_id"].as_str() == job.run_id.as_deref()
        && facts.session["flag_dismissed"] == true
    {
        return Ok(Step::Drop("dismissed"));
    }
    // 10: what a completed run means.
    let settings = Settings::live();
    let outcome = if kind == Kind::Completed {
        match decide::completed(&completed_facts(job, &facts, now, &settings)) {
            Completed::Drop(word) => return Ok(Step::Drop(word)),
            Completed::Wait(seconds) => return Ok(Step::Later(now + seconds)),
            Completed::Send(outcome) => Some(outcome),
        }
    } else {
        None
    };
    // 11: the waiting rules.
    let background = matches!(outcome, Some(Outcome::Finished { background: true }));
    if background && jobs::later_in_series(&core.app_pool, job).await? {
        return Ok(Step::Drop("series"));
    }
    let wait = decide::wait(&decide::WaitFacts {
        event_at: job.event_at,
        now,
        needs_you: kind.needs_you(),
        background,
        limit: matches!(kind, Kind::Limited | Kind::Resumed),
        last_look: presence::last_look(&job.person, &chat, now),
        elsewhere: presence::active_elsewhere(&job.person, &job.device_id, now),
        last_at_place: if background {
            jobs::last_sent_at(&core.app_pool, &job.device_id, &job.place, now).await?
        } else {
            None
        },
    });
    let reminder = match wait {
        Wait::Send => false,
        Wait::Remind => true,
        Wait::Until(at) => return Ok(Step::Later(at)),
        Wait::Seen => return Ok(Step::Drop("seen")),
    };
    // 12: the switch for the final kind.
    let switch = outcome.map_or(
        match kind {
            Kind::Approval | Kind::Decision | Kind::Help => Switch::NeedsYou,
            Kind::Stopped | Kind::Limited => Switch::Stopped,
            Kind::Resumed => Switch::Resumed,
            Kind::Completed => Switch::Finished,
            Kind::ModelProblem => Switch::ModelProblem,
            // Decided above, by the type of its entry.
            Kind::Message | Kind::Reminder => Switch::Messages,
        },
        Outcome::switch,
    );
    let switches = device.switches;
    let on = match switch {
        Switch::NeedsYou => switches.needs_you,
        Switch::Stopped => switches.stopped,
        Switch::Resumed => switches.resumed,
        Switch::Finished => switches.finished,
        Switch::Scheduled => switches.scheduled,
        Switch::ModelProblem => switches.model_problem,
        Switch::Messages => switches.messages,
    };
    let agent = facts.session["agent_id"].as_str();
    let news = crate::news::type_of(kind, outcome);
    if !on {
        return Ok(Step::Drop("off"));
    }
    let (choices, _) = choices::read(&core.app_pool, &job.person).await?;
    if let Some(word) = refused_by(&choices, storage, &job.person, news, agent, now).await? {
        return Ok(Step::Drop(word));
    }
    // 13: the hourly limit.
    let (every, needs) = jobs::sent_last_hour(&core.app_pool, &job.device_id, now).await?;
    let others = every - needs;
    let limited = if kind.needs_you() || switch == Switch::NeedsYou {
        needs >= NEEDS_PER_HOUR
    } else {
        others >= PER_HOUR
    };
    if limited {
        return Ok(Step::Drop("limit"));
    }
    if switch == Switch::NeedsYou && !job.urgent {
        jobs::set_needs_you(&core.app_pool, job).await?;
    }
    let mut outgoing = match kind {
        Kind::Limited | Kind::Resumed => group(&app.store, job, kind, &facts, now).await?,
        _ => single(job, kind, outcome, reminder, &facts),
    };
    if let Some(Outcome::Scheduled { .. }) = outcome {
        if let Some(task) = facts.run["module_binding"]["automation_id"].as_str() {
            let place = format!("auto:{task}");
            jobs::set_place(&core.app_pool, job, &place).await?;
            outgoing.place = place;
        }
    }
    if kind == Kind::Approval && owner == job.person && choices.lock_approve() {
        // Approved there only when the text says all of it, and only what they asked for themselves.
        if let Some(body) = whole_approval(&facts.run, &owner) {
            outgoing.body = body;
            outgoing.buttons = vec!["approve", "deny"];
        }
    }
    if outcome == Some(Outcome::Question) && owner == job.person {
        if let Some(choice) = asked_choice(storage, &owner, &chat, job.run_id.as_deref()).await? {
            outgoing.body = choice.0;
            outgoing.buttons = vec!["choice"];
            outgoing.asks = json!({"choice": choice.1});
        }
    }
    let listed = choices.page(news, agent);
    if !listed {
        // Nothing on the Notifications page that a reminder could bring back.
        outgoing.buttons.retain(|button| *button != "later");
    }
    let alone = !listed || background || kind == Kind::Limited;
    if let (Some(place), Some(agent)) = (shared_place(alone, news, agent), agent) {
        together(storage, job, news, agent, place, &mut outgoing, now).await?;
    }
    if !kind.needs_you() && others == PER_HOUR - 1 {
        outgoing.body = format!("{} {MORE}", outgoing.body);
    }
    Ok(Step::Send(outgoing))
}

/// Why type `kind`, from `agent` when it comes from one, does not go to the person's phone now:
/// `off`, or `quiet` in their quiet hours. `None` when it does.
async fn unwanted(
    storage: &StorageStore,
    person: &str,
    kind: &str,
    agent: Option<&str>,
    now: i64,
) -> Result<Option<&'static str>> {
    let (choices, _) = choices::read(&storage.core.app_pool, person).await?;
    refused_by(&choices, storage, person, kind, agent, now).await
}

async fn refused_by(
    choices: &Choices,
    storage: &StorageStore,
    person: &str,
    kind: &str,
    agent: Option<&str>,
    now: i64,
) -> Result<Option<&'static str>> {
    if !choices.phone(kind, agent) {
        return Ok(Some("off"));
    }
    let minute = crate::news::minute(storage, person, now).await?;
    Ok(choices.quiet(kind, minute).then_some("quiet"))
}

/// The text of the waiting approval of `run` that `owner` asked for, when a notification can say
/// all of it ([`decide::whole_approval`]).
fn whole_approval(run: &Value, owner: &str) -> Option<String> {
    let theirs = run["requester_user_id"]
        .as_str()
        .is_none_or(|by| by == owner);
    decide::whole_approval(&run["pending"]).filter(|_| theirs)
}

/// Options a notification has buttons for, and the most characters one shows.
const OPTIONS: usize = 2;
const OPTION_MAX: usize = 30;

/// The one open question with few options that run `run_id` put to the person, as the worker
/// answers it, `{"panel", "revision", "options": [{"id", "label"}]}`, under the question itself: the
/// reply beside it need not repeat it. `None` when the question does not fit whole.
async fn asked_choice(
    storage: &StorageStore,
    owner: &str,
    chat: &str,
    run_id: Option<&str>,
) -> Result<Option<(String, Value)>> {
    let cards = storage
        .for_user(owner)
        .await?
        .base_chat_components(chat)
        .await?;
    Ok(one_choice(&cards, run_id))
}

fn one_choice(cards: &[Value], run_id: Option<&str>) -> Option<(String, Value)> {
    let mut open = cards.iter().filter(|row| {
        let card = &row["component"];
        card["authority"] == "user_reply"
            && card["lifecycle"]["user_state"].is_null()
            && card["lifecycle"]["dismissed"] != true
    });
    let (Some(row), None) = (open.next(), open.next()) else {
        return None;
    };
    let card = &row["component"];
    let options = card["data"]["options"].as_array()?;
    let short = |text: &Value, most: usize| {
        text.as_str()
            .filter(|text| !text.is_empty() && text.chars().count() <= most)
            .map(str::to_owned)
    };
    if card["type"] != "choice" || row["run_id"].as_str() != run_id || options.len() > OPTIONS {
        return None;
    }
    let options: Vec<Value> = options
        .iter()
        .map(|one| {
            Some(json!({"id": short(&one["id"], 64)?, "label": short(&one["label"], OPTION_MAX)?}))
        })
        .collect::<Option<_>>()?;
    let question = decide::whole_question(card["data"]["prompt"].as_str()?)?;
    (!options.is_empty()).then(|| {
        let asked = json!({"panel": card["id"], "revision": row["revision"], "options": options});
        (question, asked)
    })
}

/// The one place for what `agent` finished, or what stopped; `None` for a notification that stands
/// `alone`. Only entries on the Notifications page can be counted, so without them each chat keeps
/// its own place.
fn shared_place(alone: bool, news: &str, agent: Option<&str>) -> Option<String> {
    (!alone && matches!(news, FINISHED | FAILED))
        .then(|| agent.map(|agent| format!("agent:{news}:{agent}")))
        .flatten()
}

/// Shows what `agent` finished, or what stopped, in its one place: while earlier ones there
/// are unread, the new one says how many there are and opens the Notifications page.
async fn together(
    storage: &StorageStore,
    job: &mut Job,
    news: &str,
    agent: &str,
    place: String,
    outgoing: &mut Outgoing,
    now: i64,
) -> Result<()> {
    let pool = &storage.core.app_pool;
    jobs::set_place(pool, job, &place).await?;
    let before = jobs::unread_at_place(pool, &job.device_id, &place, now).await?;
    outgoing.place = place;
    if before > 0 {
        outgoing.body = decide::together(news, before + 1, &outgoing.title, &outgoing.body);
        outgoing.title = help_alerts::agent_name(storage, agent).await?;
        outgoing.chat = None;
        outgoing.page = Some("/notifications".to_owned());
        outgoing.buttons = vec!["all"];
    }
    Ok(())
}

/// What checks 1 to 5 read about the device, the account, the sign-in and the server key.
struct Gate<'a> {
    device: &'a Device,
    person: &'a str,
    /// The person's account record, `None` when it is gone.
    account: Option<&'a Value>,
    audience: Audience,
    /// A request for staff: whether the person is staff of that agent decides instead of the
    /// audience ([`help_step`]); an audience of nobody stops it all the same.
    for_staff: bool,
    /// Whether the app has a public address to open.
    origin: bool,
    expires_at: i64,
    /// Whether the device's sign-in record still exists.
    signed_in: bool,
    /// The current server key's id.
    key_id: &'a str,
    now: i64,
}

/// Why checks 1 to 5 refuse a send, and whether the device is ended with it.
#[derive(Debug, PartialEq, Eq)]
struct Refusal {
    word: &'static str,
    end: Option<End>,
}

fn refuse(word: &'static str) -> Option<Refusal> {
    Some(Refusal { word, end: None })
}

/// Checks 1 to 5 in order, over already-read facts: `None` lets the send go on.
fn gate(facts: &Gate) -> Option<Refusal> {
    let device = facts.device;
    // 1: the device is on and belongs to the person, and the audience includes them.
    if !device.on || device.user_id != facts.person {
        return refuse("device");
    }
    let Some(account) = facts.account else {
        return refuse("device");
    };
    let admitted = Principal::from_account(account).is_ok_and(|principal| {
        principal.active()
            && principal.role != webagent_access::Role::Guest
            && !principal.test_account
            && if facts.for_staff {
                facts.audience != Audience::Off
            } else {
                facts.audience.admits(principal.administrator())
            }
    });
    if !admitted || !facts.origin {
        return refuse("audience");
    }
    // 2: still in time.
    if facts.expires_at <= facts.now {
        return refuse("late");
    }
    // 3: the account's password or sign-in settings did not change.
    if account["generation"].as_str() != Some(device.generation.as_str()) {
        return Some(Refusal {
            word: "account_changed",
            end: Some(End::AccountChanged),
        });
    }
    // 4: the sign-in exists, or simply ran out.
    if !facts.signed_in && device.auth_expires > facts.now {
        return Some(Refusal {
            word: "revoked",
            end: Some(End::Revoked),
        });
    }
    // 5: subscribed with the current server key.
    if device.key_id != facts.key_id {
        return refuse("key");
    }
    None
}

/// The checks and message of a model-problem push, after checks 1 to 5: the outage is still
/// open with the same outage time, the device's Model problem switch is on and the hourly
/// limit allows it. No job is queued for recovery.
async fn model_step(
    app: &App,
    storage: &StorageStore,
    job: &Job,
    device: &Device,
    now: i64,
) -> Result<Step> {
    let (Some(target), Some(outage)) = (job.target.as_deref(), job.outage) else {
        return Ok(Step::Drop("handled"));
    };
    let row = sqlx::query("SELECT active,outage_since FROM model_health WHERE target=?")
        .bind(target)
        .fetch_optional(&storage.core.models_pool)
        .await?;
    let Some(row) = row else {
        return Ok(Step::Drop("handled"));
    };
    let active: i64 = row.get("active");
    let outage_since: i64 = row.get("outage_since");
    if active != 0 || outage_since != outage {
        return Ok(Step::Drop("handled"));
    }
    if !device.switches.model_problem {
        return Ok(Step::Drop("off"));
    }
    if let Some(word) = unwanted(storage, &job.person, choices::MODEL, None, now).await? {
        return Ok(Step::Drop(word));
    }
    let (every, needs) = jobs::sent_last_hour(&storage.core.app_pool, &job.device_id, now).await?;
    if every - needs >= PER_HOUR {
        return Ok(Step::Drop("limit"));
    }
    let name = app
        .store
        .models_repository()
        .model_target_name(target)
        .await?;
    Ok(Step::Send(Outgoing {
        title: webagent_configuration::brand::name(),
        body: decide::body(Text::ModelProblem { name: &name }),
        chat: None,
        page: None,
        place: job.place.clone(),
        silent: false,
        group: Vec::new(),
        buttons: vec!["model"],
        asks: Value::Null,
    }))
}

/// The checks and the words of a notification about a message (docs/app-messages.md), after checks
/// 1 to 5: it is still unread, still the newest one of its side, and the person is still the one
/// it is for; then the Messages switch and the ordinary hourly limit.
async fn message_step(
    storage: &StorageStore,
    job: &Job,
    device: &Device,
    administrator: bool,
    now: i64,
) -> Result<Step> {
    let (Some(conversation), Some(number)) =
        (job.target.as_deref(), message::number_of(&job.event_id))
    else {
        return Ok(Step::Drop("handled"));
    };
    let Some(news) = webagent_app_messages::unread_message(storage, conversation, number).await?
    else {
        return Ok(Step::Drop("handled"));
    };
    let reaches = if news.to_team {
        administrator
    } else {
        news.user == job.person
    };
    if !reaches {
        return Ok(Step::Drop("no_access"));
    }
    if !device.switches.messages {
        return Ok(Step::Drop("off"));
    }
    if let Some(word) = unwanted(storage, &job.person, choices::MESSAGE, None, now).await? {
        return Ok(Step::Drop(word));
    }
    let (every, needs) = jobs::sent_last_hour(&storage.core.app_pool, &job.device_id, now).await?;
    if every - needs >= PER_HOUR {
        return Ok(Step::Drop("limit"));
    }
    let page = if news.to_team {
        "/admin/messages/"
    } else {
        "/notifications/"
    };
    Ok(Step::Send(Outgoing {
        title: webagent_configuration::brand::name(),
        body: decide::body(Text::Message {
            subject: &news.subject,
            to_team: news.to_team,
            answer_needed: news.answer_needed,
        }),
        chat: None,
        page: Some(format!("{page}{conversation}")),
        place: job.place.clone(),
        silent: false,
        group: Vec::new(),
        buttons: vec!["message"],
        asks: Value::Null,
    }))
}

/// The checks and the words of a reminder the person asked for, after checks 1 to 5: its entry on
/// the Notifications page is still unread and they may still see the chat. Quiet hours let it
/// through, because the person chose the time.
async fn reminder_step(app: &App, job: &Job, device: &Device) -> Result<Step> {
    let core: &StoreCore = &app.store.0.core;
    let entry = match agent_news::reminder_of(&job.event_id) {
        Some(id) => agent_news::one(&core.app_pool, &job.person, id).await?,
        None => None,
    };
    let Some(entry) = entry.filter(|entry| entry.read_at.is_none()) else {
        return Ok(Step::Drop("handled"));
    };
    let access =
        webagent_app_chat_access::resolve_store(&app.store, &entry.session_id, &job.person).await;
    let owner = job.owner_user.as_deref().unwrap_or_default();
    match may_see(access.as_ref().map(|a| a.owner_id.as_str()), owner) {
        Some(true) => {}
        Some(false) => return Ok(Step::Drop("no_access")),
        None => anyhow::bail!("Chat unavailable"),
    }
    let (choices, _) = choices::read(&core.app_pool, &job.person).await?;
    let on = match entry.kind.as_str() {
        choices::FAILED => device.switches.stopped,
        choices::FINISHED => device.switches.finished,
        choices::RESUMED => device.switches.resumed,
        choices::SCHEDULED => device.switches.scheduled,
        _ => device.switches.needs_you,
    };
    if !on || !choices.phone(&entry.kind, Some(&entry.agent_id)) {
        return Ok(Step::Drop("off"));
    }
    let said = core.unseal(&entry.body)?;
    Ok(Step::Send(Outgoing {
        title: said["title"].as_str().unwrap_or("Chat").to_owned(),
        body: format!(
            "You asked to be reminded. {}",
            said["text"].as_str().unwrap_or("")
        ),
        chat: Some(entry.session_id),
        page: None,
        place: job.place.clone(),
        silent: false,
        group: Vec::new(),
        buttons: match entry.kind.as_str() {
            choices::NEEDS => vec!["answer", "later"],
            choices::FINISHED => vec!["result", "later"],
            _ => vec!["open", "later"],
        },
        asks: Value::Null,
    }))
}

/// The checks and the words of a notification about a request for staff, after checks 1 to 5. Who
/// gets one did not join the chat, so it is not the chat's access that decides but whether the
/// request still waits, staff may join, and the person is staff of the agent now.
async fn help_step(
    storage: &StorageStore,
    job: &Job,
    device: &Device,
    staff_only: bool,
    now: i64,
) -> Result<Step> {
    let (Some(chat), Some(owner)) = (job.session_id.as_deref(), job.owner_user.as_deref()) else {
        return Ok(Step::Drop("handled"));
    };
    let Some(request) = help::request_of(owner, &job.event_id) else {
        return Ok(Step::Drop("handled"));
    };
    let at = u64::try_from(now).unwrap_or(0);
    let Some(waiting) = help_alerts::waiting(storage, owner, chat, request, at).await? else {
        return Ok(Step::Drop("handled"));
    };
    if waiting.ran_out || !waiting.may_join {
        return Ok(Step::Drop("handled"));
    }
    if !help_alerts::is_staff(storage, &job.person, &waiting.agent_id).await? {
        return Ok(Step::Drop("no_access"));
    }
    // They have the question whether to join in front of them, or had.
    let last_look = presence::last_look(&job.person, chat, now);
    if last_look.is_some_and(|look| look >= job.event_at) {
        return Ok(Step::Drop("seen"));
    }
    let wait = decide::wait(&decide::WaitFacts {
        event_at: job.event_at,
        now,
        needs_you: true,
        background: false,
        limit: false,
        last_look,
        elsewhere: presence::active_elsewhere(&job.person, &job.device_id, now),
        last_at_place: None,
    });
    if let Wait::Until(at) = wait {
        return Ok(Step::Later(at));
    }
    if !staff_only && !device.switches.needs_you {
        return Ok(Step::Drop("off"));
    }
    let agent = Some(waiting.agent_id.as_str());
    // They chose the time of a reminder they asked for, so quiet hours let it through.
    let asked_for = help::is_asked_for(owner, &job.event_id);
    if let Some(word) = unwanted(storage, &job.person, choices::HELP, agent, now)
        .await?
        .filter(|word| !(asked_for && *word == "quiet"))
    {
        return Ok(Step::Drop(word));
    }
    let (_, needs) = jobs::sent_last_hour(&storage.core.app_pool, &job.device_id, now).await?;
    if needs >= NEEDS_PER_HOUR {
        return Ok(Step::Drop("limit"));
    }
    Ok(Step::Send(Outgoing {
        title: help_alerts::agent_name(storage, &waiting.agent_id).await?,
        body: decide::body(Text::Help {
            reminder: help::is_reminder(owner, &job.event_id),
        }),
        chat: job.session_id.clone(),
        page: None,
        place: job.place.clone(),
        silent: false,
        group: Vec::new(),
        buttons: vec!["join", "later"],
        asks: Value::Null,
    }))
}

/// Check 6 over the access read (the chat's owner): `Some(true)` when the person is in the chat
/// and its owner is still `owner`; `Some(false)` for a chat that moved to another owner, or a
/// refusal (access lost, staff who did not join); `None` for an error that is no refusal (a busy
/// database), which is looked at again.
pub(crate) fn may_see(access: Result<&str, &anyhow::Error>, owner: &str) -> Option<bool> {
    match access {
        Ok(chat_owner) => Some(chat_owner == owner),
        Err(error) if webagent_app_chat_access::is_refusal(error) => Some(false),
        Err(_) => None,
    }
}

/// A chat left out of the chat list: never a notification about it.
pub(crate) fn unlisted(session: &Value) -> bool {
    !matches!(session["designer_hidden"], Value::Null | Value::Bool(false))
}

/// The last message, or the last call, for a device.
fn device_step(job: &Job, device: &Device, now: i64) -> Step {
    if job.expires_at <= now {
        return Step::Drop("late");
    }
    if job.kind == jobs::LAST_CALL && !device.on {
        return Step::Drop("device");
    }
    let body = match (job.kind.as_str(), job.place.as_str()) {
        (jobs::LAST_CALL, _) => "Open the app on this device to keep notifications.",
        (_, "device") => {
            "Notifications stopped here. Open the app on this device to start them again."
        }
        _ => "Notifications are off on this device.",
    };
    Step::Send(Outgoing {
        title: webagent_configuration::brand::name(),
        body: body.to_owned(),
        chat: None,
        page: None,
        place: job.place.clone(),
        silent: true,
        group: Vec::new(),
        buttons: Vec::new(),
        asks: Value::Null,
    })
}

/// What the sender read about the chat and its run.
pub(crate) struct ChatFacts {
    pub(crate) session: Value,
    pub(crate) run: Value,
    pub(crate) title: String,
    helper: bool,
    /// The newest chat rows, oldest first.
    rows: Vec<Value>,
    /// When the person wrote their own messages among them.
    pub(crate) own_messages: Vec<i64>,
    /// `message_meta:{run}` of the run.
    meta: Value,
    /// The run's error in the safe wording every chat reader sees (`run_view.public_error`).
    public_error: String,
}

/// Check 6 and everything the later checks read: `None` when the person may no longer see
/// the chat as its owner or a participant, or it moved to another owner.
pub(crate) async fn chat_facts(
    store: &Store,
    job: &Job,
    chat: &str,
    owner: &str,
) -> Result<Option<ChatFacts>> {
    let access = webagent_app_chat_access::resolve_store(store, chat, &job.person).await;
    match may_see(access.as_ref().map(|a| a.owner_id.as_str()), owner) {
        Some(true) => {}
        Some(false) => return Ok(None),
        // Not a refusal (a busy database): the job is looked at again.
        None => {
            return Err(access
                .err()
                .unwrap_or_else(|| anyhow::anyhow!("Chat unavailable")))
        }
    }
    let storage = store.0.for_user(owner).await?;
    let Some(session) = storage.get(&format!("session:{chat}")).await? else {
        return Ok(None);
    };
    let Some(run_id) = job.run_id.as_deref() else {
        return Ok(None);
    };
    let Some(run) = StoreCore::run_fields(&storage, &format!("run:{run_id}")).await? else {
        return Ok(None);
    };
    let meta = storage
        .get(&format!("message_meta:{run_id}"))
        .await?
        .unwrap_or_default();
    let public_error = storage
        .get(&format!("run_view:{run_id}"))
        .await?
        .and_then(|view| view["public_error"].as_str().map(str::to_owned))
        .unwrap_or_default();
    let (rows, _) = storage.chat_snapshot_before(chat, i64::MAX, ROWS).await?;
    let mut own_messages = Vec::new();
    for row in rows.iter().filter(|row| row["role"] == "user") {
        let Some(at) = row["created_at"].as_i64() else {
            continue;
        };
        let Some(id) = row["run_id"].as_str() else {
            continue;
        };
        let row_meta = storage
            .get(&format!("message_meta:{id}"))
            .await?
            .unwrap_or_default();
        // Only the person's own messages: in a shared chat another participant's message
        // does not answer this person's notification. Rows without an author are the owner's.
        let author = row_meta["author_id"].as_str().unwrap_or(owner);
        if row_meta["platform_notice"].is_null()
            && row_meta["agent_message"].is_null()
            && author == job.person
        {
            own_messages.push(at);
        }
    }
    let parent = session["parent_session_id"]
        .as_str()
        .or_else(|| session["notify_session_id"].as_str())
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    // Somebody who sees the chat only from joining gets its replaced title, as in the app.
    let own_title = match &access {
        Ok(access) => webagent_app_chat_access::replaced_title(store, access).await?,
        Err(_) => None,
    }
    .unwrap_or_else(|| title_of(&session));
    // The main chat's title only when the person may see that chat too and it is listed;
    // otherwise the helper chat's own title alone.
    let mut title = own_title.clone();
    if let Some(parent) = &parent {
        let reach = webagent_app_chat_access::resolve_store(store, parent, &job.person).await;
        if may_see(reach.as_ref().map(|a| a.owner_id.as_str()), owner) == Some(true) {
            if let Some(main) = storage.get(&format!("session:{parent}")).await? {
                if !unlisted(&main) {
                    let main_title = match &reach {
                        Ok(access) => {
                            webagent_app_chat_access::replaced_title(store, access).await?
                        }
                        Err(_) => None,
                    }
                    .unwrap_or_else(|| title_of(&main));
                    title = format!("{main_title} \u{203a} {own_title}");
                }
            }
        }
    }
    Ok(Some(ChatFacts {
        session,
        run: Value::clone(&run),
        title,
        helper: parent.is_some(),
        rows,
        own_messages,
        meta,
        public_error,
    }))
}

fn title_of(session: &Value) -> String {
    session["title"]
        .as_str()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .unwrap_or("Chat")
        .to_owned()
}

/// Check 7: the event is still true. Continued: the run still runs and no new wait began.
pub(crate) fn still_true(kind: Kind, run: &Value, owner: &str, event_id: &str) -> bool {
    if kind == Kind::Resumed {
        return matches!(run["status"].as_str(), Some("running" | "queued"))
            && run["limit_wait"].is_null()
            && run["balance_wait"].is_null();
    }
    run_event(run, owner).is_some_and(|event| {
        webagent_notifications::staging::event_id(owner, &event.key) == event_id
    })
}

/// The text of a chat row.
fn row_text(row: &Value) -> &str {
    row["content"]
        .as_str()
        .or_else(|| row["content"]["text"].as_str())
        .unwrap_or("")
}

/// The run's newest reply.
fn reply<'a>(facts: &'a ChatFacts, run_id: Option<&str>) -> &'a str {
    facts
        .rows
        .iter()
        .rev()
        .find(|row| row["role"] == "assistant" && row["run_id"].as_str() == run_id)
        .map_or("", row_text)
}

pub(crate) fn completed_facts<'a>(
    job: &Job,
    facts: &'a ChatFacts,
    now: i64,
    settings: &Settings,
) -> decide::CompletedFacts<'a> {
    let run = &facts.run;
    let started = if run["module_binding"]["automation_id"].is_string() {
        Started::Automation {
            reminder: run["module_binding"]["reminder"] == true,
        }
    } else if !run["received_agent_message"].is_null() {
        Started::Agent
    } else if !facts.meta["platform_notice"].is_null() {
        let notices = facts.meta["platform_notice"]["notices"].as_array();
        Started::Background {
            helper_approvals_only: notices.is_some_and(|notices| {
                !notices.is_empty()
                    && notices
                        .iter()
                        .all(|notice| notice["status"] == "waiting_approval")
            }),
        }
    } else {
        Started::Person
    };
    let created = run["created_at"].as_i64().unwrap_or(job.event_at);
    decide::CompletedFacts {
        helper: facts.helper,
        started,
        closing: &run["closing"],
        closing_pending: &run["closing_pending"],
        age: now - job.event_at,
        ends_in_question: decide::ends_in_question(reply(facts, job.run_id.as_deref())),
        run_seconds: job.event_at - created,
        since_own_message: facts.own_messages.iter().max().map(|at| job.event_at - at),
        finished_after: i64::try_from(settings.finished_after_seconds).unwrap_or(60),
    }
}

/// One notification about one run.
pub(crate) fn single(
    job: &Job,
    kind: Kind,
    outcome: Option<Outcome>,
    reminder: bool,
    facts: &ChatFacts,
) -> Outgoing {
    let run = &facts.run;
    let tool = decide::tool_words(run["pending"]["name"].as_str().unwrap_or(""));
    let text = reply(facts, job.run_id.as_deref());
    let first = decide::first_line(text);
    let public = if facts.public_error.is_empty() {
        "This run stopped".to_owned()
    } else {
        facts.public_error.clone()
    };
    let body = match (kind, outcome) {
        (Kind::Approval, _) if reminder => decide::body(Text::Reminder { tool: &tool }),
        (Kind::Approval, _) => decide::body(Text::Approval {
            tool: &tool,
            line: &first,
        }),
        (Kind::Decision, _) => decide::body(Text::Decision { tool: &tool }),
        (Kind::Stopped, _) if run["status"] == "failed" => {
            decide::body(Text::Failed { reason: &public })
        }
        (Kind::Stopped, _) => decide::body(Text::Stopped { reason: &public }),
        (_, Some(Outcome::Question)) => decide::body(Text::Completed {
            outcome: Outcome::Question,
            line: &decide::question_line(text),
        }),
        (_, Some(outcome)) => decide::body(Text::Completed {
            outcome,
            line: &first,
        }),
        _ => first,
    };
    Outgoing {
        title: facts.title.clone(),
        body,
        chat: job.session_id.clone(),
        page: None,
        place: job.place.clone(),
        silent: false,
        group: Vec::new(),
        buttons: match (kind, outcome) {
            (Kind::Approval, _) => vec!["review", "deny"],
            (_, Some(Outcome::Question)) => vec!["answer"],
            (_, Some(Outcome::Finished { .. })) => vec!["result", "later"],
            _ if may_retry(job, kind, outcome, facts) => vec!["retry", "later"],
            (Kind::Stopped, _) | (_, Some(Outcome::CouldNot { .. })) => vec!["error", "later"],
            (_, Some(Outcome::Scheduled { .. })) => vec!["open", "later"],
            _ => vec!["open"],
        },
        asks: match (kind, run["pending"]["id"].as_str()) {
            (Kind::Approval, Some(id)) => json!({"approval": id}),
            _ => Value::Null,
        },
    }
}

/// Whether "Try again" can be sent from the notification: the run is over without its result, and
/// it is the person's own chat, where they may write, not a helper's.
fn may_retry(job: &Job, kind: Kind, outcome: Option<Outcome>, facts: &ChatFacts) -> bool {
    let over = match kind {
        Kind::Stopped => facts.run["status"] != "paused",
        _ => matches!(outcome, Some(Outcome::CouldNot { .. })),
    };
    over && !facts.helper && job.owner_user.as_deref() == Some(job.person.as_str())
}

/// How far back a grouped notice looks for chats it names again (a limit lasts at most a day).
const GROUP_MEMORY: i64 = 24 * 3600;

/// What the person of a notification reads about a run that waits for its payer's balance.
pub(crate) fn balance_sentence(run: &Value, reader: Reader) -> &'static str {
    // Stored before the run said why: the plan is the only reason there was.
    let reason = stored_reason(&run["balance_wait"]["reason"]);
    let reason = reason.unwrap_or(CatalogReason::NotIncluded);
    // Its jobs end long before such a wait does.
    catalog_switch::text(reason, Stage::Paused, reader)
}

/// The grouped continued or limit notification: every waiting job of that group for the device,
/// each checked, the chats the person sees now and those of agents they switched off left out, one
/// notification without sound.
async fn group(
    store: &Store,
    job: &Job,
    kind: Kind,
    facts: &ChatFacts,
    now: i64,
) -> Result<Outgoing> {
    let pool = &store.core.app_pool;
    let (choices, _) = choices::read(pool, &job.person).await?;
    // Whether the notice may name another chat of the group: each has an agent of its own.
    let names = |other: &Job, more: &ChatFacts, chat: &str, owner: &str| {
        still_true(kind, &more.run, owner, &other.event_id)
            && !unlisted(&more.session)
            && choices.phone(
                crate::news::type_of(kind, None),
                more.session["agent_id"].as_str(),
            )
            && presence::last_look(&other.person, chat, now).is_none_or(|at| at < other.event_at)
    };
    // Chats that continue by themselves, and chats that wait until someone continues them.
    let mut titles = Vec::new();
    let mut by_hand = Vec::new();
    // Chats that wait for their payer's balance are a group of their own, with their sentences.
    let balance = limit_group(&job.event_id) != "limit";
    let reader = if limit_group(&job.event_id) == "balance-owner" {
        payer_reader(&store.access_repository(), &job.person).await?
    } else {
        Reader::Other
    };
    let mut sentences = Vec::new();
    let mut place = |title: String, run: &Value, owner: &str| {
        sentences.push(balance_sentence(run, reader));
        if kind != Kind::Limited || continues(run, owner) {
            titles.push(title);
        } else {
            by_hand.push(title);
        }
    };
    if let Some(owner) = job.owner_user.as_deref() {
        place(facts.title.clone(), &facts.run, owner);
    }
    let mut named = vec![job.session_id.clone()];
    let mut group = Vec::new();
    for other in jobs::take_group(pool, job, now).await? {
        let (Some(chat), Some(owner)) = (other.session_id.clone(), other.owner_user.clone()) else {
            group.push((other, false));
            continue;
        };
        let mut keep = false;
        // An error is not a refusal: that job stays waiting and is looked at again.
        let Ok(found) = chat_facts(store, &other, &chat, &owner).await else {
            continue;
        };
        if let Some(more) = found {
            if names(&other, &more, &chat, &owner) {
                place(more.title, &more.run, owner.as_str());
                named.push(other.session_id.clone());
                keep = true;
            }
        }
        group.push((other, keep));
    }
    // This notice replaces the earlier one of its kind (same tag): it names their chats too
    // while each is still true, so a later notice never names fewer chats than are waiting.
    for sent in jobs::sent_in_group(pool, job, now - GROUP_MEMORY).await? {
        if named.contains(&sent.session_id) {
            continue;
        }
        let (Some(chat), Some(owner)) = (sent.session_id.clone(), sent.owner_user.clone()) else {
            continue;
        };
        if let Ok(Some(more)) = chat_facts(store, &sent, &chat, &owner).await {
            if names(&sent, &more, &chat, &owner) {
                place(more.title, &more.run, owner.as_str());
                named.push(sent.session_id.clone());
            }
        }
    }
    let daily = facts.run["error"]
        .as_str()
        .is_some_and(|error| error.starts_with("Daily usage limit reached"));
    let body = if balance && kind == Kind::Limited {
        titles.append(&mut by_hand);
        let same = sentences.windows(2).all(|pair| pair[0] == pair[1]);
        decide::body(Text::Waiting {
            titles: &titles,
            sentence: sentences.first().copied().filter(|_| same),
        })
    } else if kind == Kind::Limited {
        decide::body(Text::Limited {
            daily,
            titles: &titles,
            by_hand: &by_hand,
        })
    } else {
        decide::body(Text::Resumed {
            titles: &titles,
            limit: !balance,
        })
    };
    // Jobs left out are dropped now; the others end with this one.
    let mut members = Vec::new();
    for (other, keep) in group {
        if keep {
            members.push(other);
        } else {
            jobs::settle(pool, &other, false, "handled", now).await?;
        }
    }
    Ok(Outgoing {
        title: webagent_configuration::brand::name(),
        body,
        chat: None,
        page: None,
        place: job.place.clone(),
        silent: true,
        group: members,
        buttons: match kind {
            Kind::Limited if !balance => vec!["limits"],
            _ => Vec::new(),
        },
        asks: Value::Null,
    })
}

/// Whether a limited run continues by itself: the day's turn resumes only runs its chat's owner
/// requested (`resume_limited_runs`, root `src/access_jobs.rs`), so a participant's run in
/// someone else's shared chat stays paused until it is continued by hand. A provider's limit
/// is retried by the engine whoever asked.
pub(crate) fn continues(run: &Value, owner: &str) -> bool {
    let daily = run["error"]
        .as_str()
        .is_some_and(|error| error.starts_with("Daily usage limit reached"));
    !daily
        || run["requester_user_id"]
            .as_str()
            .is_none_or(|by| by == owner)
}

/// End a device and tell its person on their Notifications page why.
async fn end_device(storage: &StorageStore, device: &Device, end: End, now: i64) -> Result<()> {
    let mut tx = storage.core.app_pool.begin().await?;
    let ended = store::end_with_message(&mut tx, &device.id, end, now).await?;
    tx.commit().await?;
    if ended && matches!(end, End::Gone | End::AccountChanged | End::Unused) {
        tell(storage, &device.user_id, &name(&storage.core, device)).await;
    }
    Ok(())
}

fn name(core: &StoreCore, device: &Device) -> String {
    let agent = core
        .unseal(&device.sealed)
        .ok()
        .and_then(|value| value["user_agent"].as_str().map(str::to_owned))
        .unwrap_or_default();
    device_name(&agent)
}

/// The Notifications page entry for a device that stopped by itself.
async fn tell(storage: &StorageStore, person: &str, name: &str) {
    let text =
        format!("{name} no longer receives notifications. Open the app there to start them again.");
    let added = match storage.for_user(person).await {
        Ok(own) => own.add_notice("device", "info", &text).await.is_ok(),
        Err(_) => false,
    };
    if !added {
        tracing::warn!("push: a device entry could not be added");
    }
}

/// Places whose Needs you notifications on `device` are still open, and those that are over or
/// were read on the Notifications page since: closed with the next
/// message, and by the page when it opens (`PUT /push/device`).
pub(crate) async fn handled_places(
    storage: &StorageStore,
    device: &str,
    now: i64,
) -> Result<(Vec<String>, Vec<String>)> {
    let mut open = Vec::new();
    let mut closed = Vec::new();
    for sent in jobs::recent_needs(&storage.core.app_pool, device, now).await? {
        let still = match (sent.owner_user.as_deref(), sent.run_id.as_deref()) {
            // A failed read says nothing: the place stays shown (open), never closed by it.
            (Some(owner), Some(run_id)) => match storage.for_user(owner).await {
                Ok(owner_storage) => {
                    let Ok(run) =
                        StoreCore::run_fields(&owner_storage, &format!("run:{run_id}")).await
                    else {
                        open.push(sent.place);
                        continue;
                    };
                    run.and_then(|run| run_event(&run, owner))
                        .is_some_and(|event| {
                            webagent_notifications::staging::event_id(owner, &event.key)
                                == sent.event_id
                        })
                }
                Err(_) => {
                    open.push(sent.place);
                    continue;
                }
            },
            (Some(owner), None) => match help_waits(storage, owner, &sent, now).await {
                Ok(waits) => waits,
                Err(_) => {
                    open.push(sent.place);
                    continue;
                }
            },
            _ => false,
        };
        if still {
            open.push(sent.place);
        } else {
            closed.push(sent.place);
        }
    }
    let read = jobs::read_places(&storage.core.app_pool, device, now).await?;
    // A question stays true after it was read, and is over all the same.
    open.retain(|place| !read.contains(place));
    closed.extend(read);
    Ok((open, closed))
}

/// Whether the request for staff a sent notification is about still waits.
async fn help_waits(
    storage: &StorageStore,
    owner: &str,
    sent: &jobs::SentPlace,
    now: i64,
) -> Result<bool> {
    let (Some(chat), Some(request)) = (
        sent.session_id.as_deref(),
        help::request_of(owner, &sent.event_id),
    ) else {
        return Ok(false);
    };
    let now = u64::try_from(now).unwrap_or(0);
    let waiting = help_alerts::waiting(storage, owner, chat, request, now).await?;
    Ok(waiting.is_some_and(|waiting| !waiting.ran_out))
}

/// The wait after a failed post: 1, 5, 15, 30 minutes, then hourly, never past the job's end.
fn backoff(job: &Job, now: i64) -> i64 {
    let index = usize::try_from(job.attempts.saturating_sub(1)).unwrap_or(0);
    now + BACKOFF[index.min(BACKOFF.len() - 1)]
}

async fn post(app: &App, job: &mut Job, outgoing: Outgoing, health: &Mutex<Health>) -> Result<()> {
    let storage: &StorageStore = &app.store.0;
    let core = &storage.core;
    let pool = &core.app_pool;
    let now = now();
    let (Some(device), Some(origin)) =
        (device(core, &job.device_id).await?, crate::public_origin())
    else {
        return jobs::settle(pool, job, false, "device", now).await;
    };
    let Ok(to) = core
        .unseal(&device.sealed)
        .map_err(|_| ())
        .and_then(|value| Subscription::from_sealed(&value).map_err(|_| ()))
    else {
        return jobs::settle(pool, job, false, "address", now).await;
    };
    let key: ServerKey = keys::current(pool, core).await?;
    let (_, closed) = if job.event_kind().is_some() {
        handled_places(storage, &device.id, now).await?
    } else {
        (Vec::new(), Vec::new())
    };
    let closed: Vec<String> = closed
        .into_iter()
        .filter(|place| *place != outgoing.place)
        .collect();
    let navigate = crate::app_address(&origin, outgoing.chat.as_deref(), outgoing.page.as_deref());
    let urgent = job.urgent || job.kind == Kind::Stopped.as_str();
    let ttl = u64::try_from((job.expires_at - now).max(60)).unwrap_or(60);
    // Claimed just before posting: only one sender posts it.
    if !jobs::claim(pool, job, now).await? {
        return Ok(());
    }
    let message = Message {
        title: &outgoing.title,
        body: &outgoing.body,
        navigate: &navigate,
        place: &outgoing.place,
        event: &job.event_id,
        chat: outgoing.chat.as_deref(),
        page: outgoing.page.as_deref(),
        silent: outgoing.silent,
        urgent,
        ttl,
        closed: &closed,
        buttons: &outgoing.buttons,
        asks: &outgoing.asks,
    };
    let outcome = send::post(
        &to,
        &device.id,
        &key,
        &origin,
        &message,
        webagent_host_core::now(),
    )
    .await;
    let lock = || {
        health
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    let service = device.service.as_str();
    match outcome {
        Ok(200..=299) => {
            lock().delivered();
            jobs::settle(pool, job, true, "sent", now).await?;
            for member in &outgoing.group {
                jobs::settle(pool, member, true, "sent", now).await?;
            }
            let mut conn = pool.acquire().await?;
            store::record(&mut conn, &device.id, None, now).await
        }
        Ok(status @ (404 | 410)) => {
            tracing::info!(device = %device.id, service, status, "push: subscription gone");
            jobs::settle(pool, job, false, "gone", now).await?;
            end_device(storage, &device, End::Gone, now).await
        }
        Ok(status @ (429 | 406)) => {
            tracing::warn!(device = %device.id, service, status, "push: the push service asks to wait");
            jobs::later(pool, job, now + 600, now).await
        }
        Ok(status @ (401 | 403)) => {
            // Our own token, most likely: a fresh one next time, then like a failure.
            keys::forget(&key, &to.origin());
            tracing::warn!(device = %device.id, service, status, "push: push_refused");
            lock().failed(job.id, now);
            let mut conn = pool.acquire().await?;
            store::record(&mut conn, &device.id, Some("refused"), now).await?;
            jobs::later(pool, job, backoff(job, now), now).await
        }
        Ok(status @ 500..=599) => {
            tracing::warn!(device = %device.id, service, status, "push: the push service failed");
            lock().failed(job.id, now);
            jobs::later(pool, job, backoff(job, now), now).await
        }
        Ok(status) => {
            tracing::warn!(device = %device.id, service, status, "push: the push service refused a notification");
            let mut conn = pool.acquire().await?;
            store::record(&mut conn, &device.id, Some("refused"), now).await?;
            jobs::settle(pool, job, false, "refused", now).await
        }
        // Refused by our own address check: never retried, and the service is not paused.
        Err(error) if error.downcast_ref::<Refused>().is_some() => {
            tracing::warn!(device = %device.id, service, "push: address refused");
            jobs::settle(pool, job, false, "address", now).await
        }
        Err(_) => {
            tracing::warn!(device = %device.id, service, "push: push service unreachable");
            lock().failed(job.id, now);
            jobs::later(pool, job, backoff(job, now), now).await
        }
    }
}

/// One clean-up. A device whose sign-in could not be read stays as it is until the next one.
pub(crate) async fn clean_up_now(storage: &StorageStore, now: i64) -> Result<jobs::CleanUp> {
    let mut gone = Vec::new();
    for (id, key, user) in jobs::signed_in_devices(&storage.core.app_pool, now).await? {
        if matches!(signed_in(storage, &user, &key).await, Ok(false)) {
            gone.push((id, key));
        }
    }
    jobs::clean_up(&storage.core.app_pool, &gone, now).await
}

/// The hourly clean-up ([`jobs::clean_up`]), and the Notifications page entries for devices
/// that ended unused.
async fn clean_up(app: App) {
    loop {
        tokio::select! {
            () = app.stop.cancelled() => break,
            () = tokio::time::sleep(Duration::from_secs(3600)) => {},
        }
        let storage: &StorageStore = &app.store.0;
        if webagent_notifications::agent_news::clean_up(&storage.core.app_pool, now())
            .await
            .is_err()
        {
            tracing::warn!("agent news: the hourly clean-up was deferred");
        }
        match clean_up_now(storage, now()).await {
            Ok(done) => {
                for (person, id) in done.unused {
                    if let Ok(Some(device)) = device(&storage.core, &id).await {
                        tell(storage, &person, &name(&storage.core, &device)).await;
                    }
                }
            }
            Err(_) => tracing::warn!("push: the hourly clean-up was deferred"),
        }
    }
}

#[cfg(test)]
#[path = "sender_tests.rs"]
mod tests;
