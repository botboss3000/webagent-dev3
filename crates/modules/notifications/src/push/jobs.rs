//! The one writer of `push_job`: one waiting notification for one device. The relay queues a
//! staged `push.*` row for each of the person's devices whose switch may want it ([`enqueue`]),
//! in the transaction that raises the account's watermark, so a crash neither loses nor repeats
//! it. Jobs hold ids, times and a fixed result word: never a title or a line of text.
//!
//! A sender takes a job by moving its `due_at` ahead ([`take`]) and claims the post itself with
//! one more conditional statement on the value it set and the attempts it read ([`claim`]), so
//! slow checks, a clock jump or a second API process cannot post twice.
use super::events::{limit_group, Kind};
use anyhow::Result;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection, SqlitePool};
use std::sync::OnceLock;
use tokio::sync::watch;

/// Seconds a taken job is the taker's before another sender may take it.
pub const LEASE: i64 = 60;
/// Attempts after which a job is dropped.
pub const MAX_ATTEMPTS: i64 = 30;
/// Seconds an ended job is kept with its result word.
const KEEP_DONE: i64 = 2 * 86_400;
/// Seconds an ended device is kept so it can come back by itself.
const KEEP_ENDED: i64 = 30 * 86_400;
/// Seconds a removed device is kept for its last messages.
const KEEP_REMOVED: i64 = 86_400;
/// Seconds without opening after which a device gets its last call, and after which it ends.
pub const LAST_CALL_AFTER: i64 = 27 * 86_400;
pub const UNUSED_AFTER: i64 = 30 * 86_400;
/// Seconds back the last messages and the closing of handled places look.
const RECENT: i64 = 86_400;
/// Most Needs you places looked at again before a send.
const RECENT_PLACES: i64 = 10;

/// The kind of a job about the device itself: its last message after it ended.
pub const ENDING: &str = "ending";
/// The kind of the message three days before a device ends unused.
pub const LAST_CALL: &str = "last_call";

/// Create the job table and its indexes in the application database.
pub async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS push_job(
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            device_id TEXT NOT NULL,service TEXT NOT NULL,event_id TEXT NOT NULL,
            kind TEXT NOT NULL,urgent INTEGER NOT NULL DEFAULT 0,place TEXT NOT NULL,
            person TEXT NOT NULL,owner_user TEXT,session_id TEXT,run_id TEXT,
            target TEXT,outage INTEGER,
            event_at INTEGER NOT NULL,expires_at INTEGER NOT NULL,due_at INTEGER NOT NULL,
            attempts INTEGER NOT NULL DEFAULT 0,
            state TEXT NOT NULL DEFAULT 'waiting' CHECK(state IN('waiting','sent','dropped')),
            result TEXT,done_at INTEGER,UNIQUE(device_id,event_id));
        CREATE INDEX IF NOT EXISTS push_job_due ON push_job(service,state,due_at);
        CREATE INDEX IF NOT EXISTS push_job_device ON push_job(device_id,state,done_at);
        CREATE INDEX IF NOT EXISTS push_job_done ON push_job(done_at);",
    )
    .execute(pool)
    .await?;
    Ok(())
}

fn wake_signal() -> &'static watch::Sender<u64> {
    static WAKE: OnceLock<watch::Sender<u64>> = OnceLock::new();
    WAKE.get_or_init(|| watch::channel(0).0)
}

/// Wake every sender (one per push service): each holds its own receiver, so none is missed.
pub fn wake() {
    wake_signal().send_modify(|count| *count = count.wrapping_add(1));
}

/// A receiver [`wake`] signals.
#[must_use]
pub fn woken() -> watch::Receiver<u64> {
    wake_signal().subscribe()
}

/// One staged push row as the relay hands it over.
#[derive(Clone, Copy, Debug)]
pub struct Staged<'a> {
    pub event_id: &'a str,
    pub kind: Kind,
    pub person: &'a str,
    /// The account whose database staged it: the chat's owner.
    pub owner: &'a str,
    pub session_id: &'a str,
    pub run_id: Option<&'a str>,
    pub event_at: i64,
    /// When it ends if that is before the kind's own lifetime does.
    pub expires_at: Option<i64>,
}

/// The place (the browser's `tag`) an event is shown in at first; events of one place are one
/// group of limit notifications. The sender may move a completed reminder to its task's own
/// place.
#[must_use]
pub fn place(kind: Kind, chat: &str, event_id: &str) -> String {
    match kind {
        Kind::Approval | Kind::Decision | Kind::Help => format!("needs:{chat}"),
        Kind::Limited | Kind::Resumed => limit_group(event_id).to_owned(),
        Kind::Stopped | Kind::Completed => format!("chat:{chat}"),
        Kind::ModelProblem => "model".to_owned(),
        Kind::Message => "message".to_owned(),
        Kind::Reminder => format!("remind:{chat}"),
    }
}

/// The device switches that let a kind through. A completed run is queued when any switch it
/// may end under is on, because only the sender can tell them apart.
fn switch(kind: Kind) -> &'static str {
    match kind {
        Kind::Approval | Kind::Decision => "needs_you=1",
        // Only the sender knows whether the person has switches at all.
        Kind::Help | Kind::Reminder => "1=1",
        Kind::Stopped | Kind::Limited => "stopped=1",
        Kind::Resumed => "resumed=1",
        Kind::Completed => "(needs_you=1 OR stopped=1 OR finished=1 OR scheduled=1)",
        Kind::ModelProblem => "model_problem=1",
        Kind::Message => "messages=1",
    }
}

/// Queue `staged` for each of the person's devices that is on and whose switches may want it,
/// inside the relay's transaction. A row already past its lifetime is not queued. Returns how
/// many jobs were queued.
pub async fn enqueue(conn: &mut SqliteConnection, staged: Staged<'_>, now: i64) -> Result<u64> {
    let lifetime = staged.event_at.saturating_add(staged.kind.lifetime());
    let expires = staged.expires_at.map_or(lifetime, |at| at.min(lifetime));
    if expires <= now {
        return Ok(0);
    }
    let sql = format!(
        "INSERT OR IGNORE INTO push_job(device_id,service,event_id,kind,urgent,place,person,\
         owner_user,session_id,run_id,event_at,expires_at,due_at) \
         SELECT id,service,?,?,?,?,?,?,?,?,?,?,? FROM push_device \
         WHERE user_id=? AND status='on' AND {}",
        switch(staged.kind)
    );
    Ok(sqlx::query(&sql)
        .bind(staged.event_id)
        .bind(staged.kind.as_str())
        .bind(staged.kind.needs_you())
        .bind(place(staged.kind, staged.session_id, staged.event_id))
        .bind(staged.person)
        .bind(staged.owner)
        .bind(staged.session_id)
        .bind(staged.run_id)
        .bind(staged.event_at)
        .bind(expires)
        .bind(staged.event_at)
        .bind(staged.person)
        .execute(conn)
        .await?
        .rows_affected())
}

/// Queue one model-problem job for each on device of `person` with the Model problem switch on.
/// The notification's event id and place come from the target's hash, so a newer outage replaces
/// the previous one on the screen. Returns how many jobs were queued.
pub async fn enqueue_model_problem(
    pool: &SqlitePool,
    target: &str,
    outage: i64,
    person: &str,
    at: i64,
) -> Result<u64> {
    super::store::schema(pool).await?;
    let expires = at.saturating_add(Kind::ModelProblem.lifetime());
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO push_job(device_id,service,event_id,kind,urgent,place,person,\
         target,outage,event_at,expires_at,due_at) \
         SELECT id,service,?,?,0,?,?,?,?,?,?,? FROM push_device \
         WHERE user_id=? AND status='on' AND model_problem=1",
    )
    .bind(super::model::event_id(target, outage))
    .bind(Kind::ModelProblem.as_str())
    .bind(super::model::place(target))
    .bind(person)
    .bind(target)
    .bind(outage)
    .bind(at)
    .bind(expires)
    .bind(at)
    .bind(person)
    .execute(pool)
    .await?
    .rows_affected();
    if inserted > 0 {
        wake();
    }
    Ok(inserted)
}

/// The people with a device that is on and has the Messages switch on.
pub async fn message_listeners(pool: &SqlitePool) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT user_id FROM push_device WHERE status='on' AND messages=1",
    )
    .fetch_all(pool)
    .await?)
}

/// Queue one message job for each on device of `person` with the Messages switch on, due after
/// [`super::message::WAIT`]. Returns how many jobs were queued.
pub async fn enqueue_message(
    conn: &mut SqliteConnection,
    person: &str,
    conversation: &str,
    number: i64,
    at: i64,
) -> Result<u64> {
    Ok(sqlx::query(
        "INSERT OR IGNORE INTO push_job(device_id,service,event_id,kind,urgent,place,person,\
         target,event_at,expires_at,due_at) \
         SELECT id,service,?,?,0,?,?,?,?,?,? FROM push_device \
         WHERE user_id=? AND status='on' AND messages=1",
    )
    .bind(super::message::event_id(number))
    .bind(Kind::Message.as_str())
    .bind(super::message::place(conversation))
    .bind(person)
    .bind(conversation)
    .bind(at)
    .bind(at.saturating_add(Kind::Message.lifetime()))
    .bind(at.saturating_add(super::message::WAIT))
    .bind(person)
    .execute(conn)
    .await?
    .rows_affected())
}

/// Drop the waiting notifications about help request `request` of a chat of `owner`: a staff
/// member joined, or the request ended.
pub async fn drop_help(
    conn: &mut SqliteConnection,
    owner: &str,
    session: &str,
    request: &str,
    now: i64,
) -> Result<()> {
    let prefix = super::help::event_prefix(owner, request);
    sqlx::query(
        "UPDATE push_job SET state='dropped',result='handled',done_at=? WHERE state='waiting' \
         AND kind=? AND session_id=? AND substr(event_id,1,length(?))=?",
    )
    .bind(now)
    .bind(Kind::Help.as_str())
    .bind(session)
    .bind(&prefix)
    .bind(&prefix)
    .execute(conn)
    .await?;
    Ok(())
}

/// One waiting job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub id: i64,
    pub device_id: String,
    pub service: String,
    pub event_id: String,
    /// A `push.*` kind, [`ENDING`] or [`LAST_CALL`].
    pub kind: String,
    pub urgent: bool,
    pub place: String,
    pub person: String,
    pub owner_user: Option<String>,
    pub session_id: Option<String>,
    pub run_id: Option<String>,
    /// The model health target of a model problem job, or the conversation of a message.
    pub target: Option<String>,
    /// The outage time of a model problem job.
    pub outage: Option<i64>,
    pub event_at: i64,
    pub expires_at: i64,
    /// The value this sender set when it took or claimed the job.
    pub due_at: i64,
    pub attempts: i64,
}

impl Job {
    fn from_row(row: &SqliteRow) -> Self {
        Self {
            id: row.get("id"),
            device_id: row.get("device_id"),
            service: row.get("service"),
            event_id: row.get("event_id"),
            kind: row.get("kind"),
            urgent: row.get::<i64, _>("urgent") != 0,
            place: row.get("place"),
            person: row.get("person"),
            owner_user: row.get("owner_user"),
            session_id: row.get("session_id"),
            run_id: row.get("run_id"),
            target: row.get("target"),
            outage: row.get("outage"),
            event_at: row.get("event_at"),
            expires_at: row.get("expires_at"),
            due_at: row.get("due_at"),
            attempts: row.get("attempts"),
        }
    }

    /// The push event kind, `None` for messages about the device itself.
    #[must_use]
    pub fn event_kind(&self) -> Option<Kind> {
        Kind::parse(&self.kind)
    }
}

/// Take the next due job of `service`, Needs you first, by moving its `due_at` [`LEASE`]
/// seconds ahead in one conditional statement.
pub async fn take(pool: &SqlitePool, service: &str, now: i64) -> Result<Option<Job>> {
    Ok(sqlx::query(
        "UPDATE push_job SET due_at=? WHERE id=(SELECT id FROM push_job WHERE service=? \
         AND state='waiting' AND due_at<=? ORDER BY urgent DESC,due_at,id LIMIT 1) \
         AND state='waiting' RETURNING *",
    )
    .bind(now.saturating_add(LEASE))
    .bind(service)
    .bind(now)
    .fetch_optional(pool)
    .await?
    .as_ref()
    .map(Job::from_row))
}

/// When the next waiting job of `service` is due.
pub async fn next_due(pool: &SqlitePool, service: &str) -> Result<Option<i64>> {
    Ok(
        sqlx::query_scalar("SELECT MIN(due_at) FROM push_job WHERE service=? AND state='waiting'")
            .bind(service)
            .fetch_one(pool)
            .await?,
    )
}

/// The other waiting jobs of the kind and place of `job` for its device, taken together with it (grouped
/// continued and limit notifications), whatever their own due time: a group is one notice for
/// all of them. Each is leased like [`take`] and counts an attempt, so a sender that took one
/// of them on its own can no longer claim it, and a member skipped again and again still ends.
pub async fn take_group(pool: &SqlitePool, job: &Job, _now: i64) -> Result<Vec<Job>> {
    Ok(sqlx::query(
        "UPDATE push_job SET due_at=?,attempts=attempts+1 WHERE device_id=? AND kind=? \
         AND place=? AND state='waiting' AND id!=? AND attempts<? RETURNING *",
    )
    .bind(job.due_at)
    .bind(&job.device_id)
    .bind(&job.kind)
    .bind(&job.place)
    .bind(job.id)
    .bind(MAX_ATTEMPTS)
    .fetch_all(pool)
    .await?
    .iter()
    .map(Job::from_row)
    .collect())
}

/// Jobs of the kind and place of `job` sent to its device since `since`, oldest first: a grouped notice
/// replaces the one before it (same tag), so it names their chats again while still true.
pub async fn sent_in_group(pool: &SqlitePool, job: &Job, since: i64) -> Result<Vec<Job>> {
    Ok(sqlx::query(
        "SELECT * FROM push_job WHERE device_id=? AND kind=? AND place=? AND state='sent' AND done_at>? \
         ORDER BY event_at,id",
    )
    .bind(&job.device_id)
    .bind(&job.kind)
    .bind(&job.place)
    .bind(since)
    .fetch_all(pool)
    .await?
    .iter()
    .map(Job::from_row)
    .collect())
}

/// Claim the post of a taken job: one more attempt and a new lease, only if nobody else
/// touched it since. Returns whether this sender may post; `job` then holds the new values.
pub async fn claim(pool: &SqlitePool, job: &mut Job, now: i64) -> Result<bool> {
    let due = now.saturating_add(LEASE);
    let claimed = sqlx::query(
        "UPDATE push_job SET attempts=attempts+1,due_at=? \
         WHERE id=? AND state='waiting' AND due_at=? AND attempts=?",
    )
    .bind(due)
    .bind(job.id)
    .bind(job.due_at)
    .bind(job.attempts)
    .execute(pool)
    .await?
    .rows_affected()
        == 1;
    if claimed {
        job.due_at = due;
        job.attempts += 1;
    }
    Ok(claimed)
}

/// End a job as `sent` or `dropped` with its result word, under the same condition.
pub async fn settle(
    pool: &SqlitePool,
    job: &Job,
    sent: bool,
    result: &str,
    now: i64,
) -> Result<()> {
    sqlx::query(
        "UPDATE push_job SET state=?,result=?,done_at=? \
         WHERE id=? AND state='waiting' AND due_at=? AND attempts=?",
    )
    .bind(if sent { "sent" } else { "dropped" })
    .bind(result)
    .bind(now)
    .bind(job.id)
    .bind(job.due_at)
    .bind(job.attempts)
    .execute(pool)
    .await?;
    Ok(())
}

/// Look at a taken job again at `due`, under the same condition. A job past its last attempt
/// is dropped instead.
pub async fn later(pool: &SqlitePool, job: &Job, due: i64, now: i64) -> Result<()> {
    if job.attempts >= MAX_ATTEMPTS {
        return settle(pool, job, false, "attempts", now).await;
    }
    sqlx::query(
        "UPDATE push_job SET due_at=? WHERE id=? AND state='waiting' AND due_at=? AND attempts=?",
    )
    .bind(due)
    .bind(job.id)
    .bind(job.due_at)
    .bind(job.attempts)
    .execute(pool)
    .await?;
    Ok(())
}

/// Move a completed reminder to its task's own place before it is sent.
pub async fn set_place(pool: &SqlitePool, job: &mut Job, place: &str) -> Result<()> {
    sqlx::query("UPDATE push_job SET place=? WHERE id=? AND state='waiting'")
        .bind(place)
        .bind(job.id)
        .execute(pool)
        .await?;
    place.clone_into(&mut job.place);
    Ok(())
}

/// Count a completed run that turned out to be a question as Needs you (check 13 and the
/// `Urgency` header): only the sender can tell, so it was queued as an ordinary job.
pub async fn set_needs_you(pool: &SqlitePool, job: &mut Job) -> Result<()> {
    sqlx::query("UPDATE push_job SET urgent=1 WHERE id=? AND state='waiting'")
        .bind(job.id)
        .execute(pool)
        .await?;
    job.urgent = true;
    Ok(())
}

/// Notifications sent to `device` in the hour before `now`: all of them, and those
/// counted as Needs you (approvals, decisions and questions).
pub async fn sent_last_hour(pool: &SqlitePool, device: &str, now: i64) -> Result<(i64, i64)> {
    let row = sqlx::query(
        "SELECT COUNT(*) AS every,COALESCE(SUM(urgent),0) AS needs FROM push_job \
         WHERE device_id=? AND state='sent' AND done_at>?",
    )
    .bind(device)
    .bind(now - 3600)
    .fetch_one(pool)
    .await?;
    Ok((row.get("every"), row.get("needs")))
}

/// When something was last sent to `device` at `place`, if within the day before `now`.
pub async fn last_sent_at(
    pool: &SqlitePool,
    device: &str,
    place: &str,
    now: i64,
) -> Result<Option<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT MAX(done_at) FROM push_job WHERE device_id=? AND place=? AND state='sent' \
         AND done_at>?",
    )
    .bind(device)
    .bind(place)
    .bind(now - RECENT)
    .fetch_one(pool)
    .await?)
}

/// Whether a later held completed job for the same chat waits for this device (the series
/// rule: the earlier one is dropped, so a series ends in one notification).
pub async fn later_in_series(pool: &SqlitePool, job: &Job) -> Result<bool> {
    Ok(sqlx::query_scalar::<_, i64>(
        "SELECT EXISTS(SELECT 1 FROM push_job WHERE device_id=? AND session_id=? AND kind=? \
         AND state='waiting' AND id!=? AND event_at>?)",
    )
    .bind(&job.device_id)
    .bind(&job.session_id)
    .bind(&job.kind)
    .bind(job.id)
    .bind(job.event_at)
    .fetch_one(pool)
    .await?
        != 0)
}

/// How many notifications `device` was sent at `place` in the last day whose entries on the
/// Notifications page are still unread.
pub async fn unread_at_place(
    pool: &SqlitePool,
    device: &str,
    place: &str,
    now: i64,
) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COUNT(*) FROM push_job j JOIN agent_news n ON n.person=j.person \
         AND n.event_id=j.event_id WHERE j.device_id=? AND j.place=? AND j.state='sent' \
         AND j.done_at>? AND n.read_at IS NULL",
    )
    .bind(device)
    .bind(place)
    .bind(now - RECENT)
    .fetch_one(pool)
    .await?)
}

/// The places on `device` where what the last day's notification shows has been read on the
/// Notifications page since: everything sent in an agent's shared place, the newest elsewhere. A
/// question counts as over once it was read, an approval or a request for a person does not
/// ([`recent_needs`]). A reminder names its entry in its own event id.
pub async fn read_places(pool: &SqlitePool, device: &str, now: i64) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT j.place FROM push_job j LEFT JOIN agent_news n ON n.person=j.person \
         AND CASE j.kind WHEN 'push.reminder' THEN n.id=CAST(substr(j.event_id,8) AS INTEGER) \
         ELSE n.event_id=j.event_id END WHERE j.device_id=? AND j.state='sent' AND j.done_at>? \
         AND (j.place GLOB 'agent:*' OR NOT EXISTS(SELECT 1 FROM push_job l \
         WHERE l.device_id=j.device_id AND l.state='sent' AND l.place=j.place \
         AND (l.done_at,l.id)>(j.done_at,j.id))) \
         GROUP BY j.place HAVING SUM(j.urgent=1 AND j.kind<>'push.completed')=0 \
         AND COUNT(*)=COUNT(n.read_at) \
         ORDER BY MAX(j.done_at) DESC LIMIT ?",
    )
    .bind(device)
    .bind(now - RECENT)
    .bind(RECENT_PLACES)
    .fetch_all(pool)
    .await?)
}

/// A Needs you notification sent to a device in the last day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SentPlace {
    pub place: String,
    pub owner_user: Option<String>,
    pub session_id: Option<String>,
    pub run_id: Option<String>,
    pub event_id: String,
}

/// Up to ten Needs you places sent to `device` in the day before `now`, newest first.
pub async fn recent_needs(pool: &SqlitePool, device: &str, now: i64) -> Result<Vec<SentPlace>> {
    Ok(sqlx::query(
        "SELECT place,owner_user,session_id,run_id,event_id,MAX(done_at) AS at FROM push_job \
         WHERE device_id=? AND state='sent' AND urgent=1 AND done_at>? GROUP BY place \
         ORDER BY at DESC LIMIT ?",
    )
    .bind(device)
    .bind(now - RECENT)
    .bind(RECENT_PLACES)
    .fetch_all(pool)
    .await?
    .iter()
    .map(|row| SentPlace {
        place: row.get("place"),
        owner_user: row.get("owner_user"),
        session_id: row.get("session_id"),
        run_id: row.get("run_id"),
        event_id: row.get("event_id"),
    })
    .collect())
}

/// The newest notification about a chat sent to `device`: its chat and when.
pub async fn newest_sent(pool: &SqlitePool, device: &str) -> Result<Option<(String, i64)>> {
    Ok(sqlx::query(
        "SELECT session_id,done_at FROM push_job WHERE device_id=? AND state='sent' \
         AND session_id IS NOT NULL ORDER BY done_at DESC,id DESC LIMIT 1",
    )
    .bind(device)
    .fetch_optional(pool)
    .await?
    .map(|row| (row.get("session_id"), row.get("done_at"))))
}

/// Queue the last message of the device `id`, which just ended: one for each place it was sent
/// something in the last day, with the same `Topic`, so it replaces private text still waiting
/// at the push service and text already on the screen. `always` (a changed account) sends one
/// to the device's own place even when nothing was sent. Waiting jobs of other kinds are
/// dropped.
pub async fn queue_ending(
    conn: &mut SqliteConnection,
    id: &str,
    always: bool,
    now: i64,
) -> Result<()> {
    sqlx::query(
        "UPDATE push_job SET state='dropped',result='ended',done_at=? \
         WHERE device_id=? AND state='waiting' AND kind!=?",
    )
    .bind(now)
    .bind(id)
    .bind(ENDING)
    .execute(&mut *conn)
    .await?;
    let insert = "INSERT OR IGNORE INTO push_job(device_id,service,event_id,kind,place,person,\
                  event_at,expires_at,due_at) \
                  SELECT d.id,d.service,'ending:'||?||':'||p.place,?,p.place,d.user_id,?,?,? \
                  FROM push_device d JOIN ";
    sqlx::query(&format!(
        "{insert}(SELECT DISTINCT place FROM push_job WHERE device_id=? AND state='sent' \
         AND done_at>?) p WHERE d.id=?"
    ))
    .bind(now)
    .bind(ENDING)
    .bind(now)
    .bind(now + RECENT)
    .bind(now)
    .bind(id)
    .bind(now - RECENT)
    .bind(id)
    .execute(&mut *conn)
    .await?;
    if always {
        sqlx::query(&format!(
            "{insert}(SELECT 'device' AS place) p WHERE d.id=?"
        ))
        .bind(now)
        .bind(ENDING)
        .bind(now)
        .bind(now + RECENT)
        .bind(now)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    }
    wake();
    Ok(())
}

/// What the hourly clean-up did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CleanUp {
    /// Devices whose sign-in record vanished before its end (revoked by another way).
    pub revoked: u64,
    /// Devices that got their last call.
    pub last_calls: u64,
    /// `(person, device id)` of devices that ended unused.
    pub unused: Vec<(String, String)>,
}

/// The devices that are on under a sign-in that has not run out, as (device id, sign-in key,
/// person).
pub async fn signed_in_devices(
    pool: &SqlitePool,
    now: i64,
) -> Result<Vec<(String, String, String)>> {
    Ok(sqlx::query_as(
        "SELECT id,auth_key,user_id FROM push_device WHERE status='on' AND auth_expires>?",
    )
    .bind(now)
    .fetch_all(pool)
    .await?)
}

/// The hourly clean-up, a few statements on the application database and no account visited:
/// old jobs and devices go, the devices in `gone` stop as revoked (with the sign-in key
/// [`signed_in_devices`] gave; the caller found their sign-in records missing), devices not opened for 27 days get a last call, and at 30 days they end unused.
pub async fn clean_up(pool: &SqlitePool, gone: &[(String, String)], now: i64) -> Result<CleanUp> {
    let mut done = CleanUp::default();
    sqlx::query("DELETE FROM push_job WHERE state!='waiting' AND done_at<?")
        .bind(now - KEEP_DONE)
        .execute(pool)
        .await?;
    sqlx::query(
        "DELETE FROM push_device WHERE status='ended' AND (ended_at<? OR (end_reason='removed' \
         AND ended_at<? AND NOT EXISTS(SELECT 1 FROM push_job j WHERE j.device_id=push_device.id \
         AND j.state='waiting')))",
    )
    .bind(now - KEEP_ENDED)
    .bind(now - KEEP_REMOVED)
    .execute(pool)
    .await?;
    sqlx::query("DELETE FROM push_job WHERE NOT EXISTS(SELECT 1 FROM push_device d WHERE d.id=push_job.device_id)")
        .execute(pool)
        .await?;
    for (id, key) in gone {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        // Opened under another sign-in since the caller looked: it stays.
        let same = super::store::get(&mut tx, id)
            .await?
            .is_some_and(|device| device.auth_key == *key);
        if same && super::store::end(&mut tx, id, super::End::Revoked, now).await? {
            queue_ending(&mut tx, id, false, now).await?;
            done.revoked += 1;
        }
        tx.commit().await?;
    }
    done.last_calls = sqlx::query(
        "INSERT OR IGNORE INTO push_job(device_id,service,event_id,kind,place,person,event_at,\
         expires_at,due_at) SELECT id,service,'last_call:'||opened_at,?,'device',user_id,?,?,? \
         FROM push_device WHERE status='on' AND opened_at<? AND opened_at>=?",
    )
    .bind(LAST_CALL)
    .bind(now)
    .bind(now + RECENT)
    .bind(now)
    .bind(now - LAST_CALL_AFTER)
    .bind(now - UNUSED_AFTER)
    .execute(pool)
    .await?
    .rows_affected();
    let unused = sqlx::query(
        "UPDATE push_device SET status='ended',end_reason='unused',ended_at=? \
         WHERE status='on' AND opened_at<? RETURNING id,user_id",
    )
    .bind(now)
    .bind(now - UNUSED_AFTER)
    .fetch_all(pool)
    .await?;
    done.unused = unused
        .iter()
        .map(|row| (row.get("user_id"), row.get("id")))
        .collect();
    if done.last_calls > 0 {
        wake();
    }
    Ok(done)
}

#[cfg(test)]
#[path = "jobs_tests.rs"]
mod tests;
