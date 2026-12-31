//! The one writer of `push_device`: the browsers (and later installed apps) where a person
//! turned notifications on. Plain columns hold ids, the service name, a digest of the push
//! address, times, flags and the sign-in the device was last opened under; the push address,
//! its two keys and the browser's user-agent text are one sealed value.
//!
//! A device belongs to a sign-in record, which the accounts crate keeps and this one never reads:
//! the caller looks it up just before a write ([`SignIn::exists`]) and again after its commit.
//! Whoever deletes a sign-in ends its devices before it and again after its commit
//! ([`end_sign_in`]). So of a turn-on
//! and a revoke at the same moment, one always sees the other.
//!
//! A device moves to another push address only with proof that the request comes from the
//! browser it was turned on in (`proof` holds the digest of a value turning on handed out to
//! that browser once), so a sign-in that merely knows a device id cannot take it over.
use anyhow::Result;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection, SqlitePool};

/// Most devices one person has notifications on at once.
pub const MAX_DEVICES: i64 = 10;

/// Create the device table and its indexes in the application database.
pub async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS push_device(
            id TEXT PRIMARY KEY,user_id TEXT NOT NULL,service TEXT NOT NULL,
            address_digest TEXT NOT NULL UNIQUE,sealed BLOB NOT NULL,key_id TEXT NOT NULL,
            proof TEXT NOT NULL,status TEXT NOT NULL CHECK(status IN('on','ended')),end_reason TEXT,ended_at INTEGER,
            generation TEXT NOT NULL,auth_epoch INTEGER,auth_key TEXT NOT NULL,
            auth_expires INTEGER NOT NULL,
            needs_you INTEGER NOT NULL DEFAULT 1,stopped INTEGER NOT NULL DEFAULT 1,
            resumed INTEGER NOT NULL DEFAULT 1,finished INTEGER NOT NULL DEFAULT 1,
            created_at INTEGER NOT NULL,opened_at INTEGER NOT NULL,
            sent_at INTEGER,last_result TEXT,scheduled INTEGER NOT NULL DEFAULT 1,
            model_problem INTEGER NOT NULL DEFAULT 1,
            messages INTEGER NOT NULL DEFAULT 1);
        CREATE INDEX IF NOT EXISTS push_device_user ON push_device(user_id,status);
        CREATE INDEX IF NOT EXISTS push_device_auth ON push_device(auth_key);",
    )
    .execute(pool)
    .await?;
    super::jobs::schema(pool).await?;
    // Models problems and the fifth switch (reminders and scheduled tasks) came after the
    // tables; existing devices and jobs are brought up to date.
    let columns: Vec<(String, String)> = sqlx::query_as(
        "SELECT 'push_device', name FROM pragma_table_info('push_device')
         UNION ALL SELECT 'push_job', name FROM pragma_table_info('push_job')",
    )
    .fetch_all(pool)
    .await?;
    let has = |table: &str, column: &str| {
        columns
            .iter()
            .any(|(name_table, name)| name_table == table && name == column)
    };
    if !has("push_device", "scheduled") {
        sqlx::query("ALTER TABLE push_device ADD COLUMN scheduled INTEGER NOT NULL DEFAULT 1")
            .execute(pool)
            .await?;
    }
    // The sixth switch (model problems) came after the table; existing devices keep it on.
    if !has("push_device", "model_problem") {
        sqlx::query("ALTER TABLE push_device ADD COLUMN model_problem INTEGER NOT NULL DEFAULT 1")
            .execute(pool)
            .await?;
    }
    // The seventh switch (messages) likewise.
    if !has("push_device", "messages") {
        sqlx::query("ALTER TABLE push_device ADD COLUMN messages INTEGER NOT NULL DEFAULT 1")
            .execute(pool)
            .await?;
    }
    if !has("push_job", "target") {
        sqlx::query("ALTER TABLE push_job ADD COLUMN target TEXT")
            .execute(pool)
            .await?;
    }
    if !has("push_job", "outage") {
        sqlx::query("ALTER TABLE push_job ADD COLUMN outage INTEGER")
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// Why a device stopped receiving notifications.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// Sign Out in that browser.
    SignedOut,
    /// The app started there signed out or as a guest.
    Left,
    /// Its sign-in was revoked by the person or an administrator.
    Revoked,
    /// The account's password, passkeys or second factors changed, or it was deactivated.
    AccountChanged,
    /// Another account opened the app there.
    OtherPerson,
    /// The push service no longer knows the address.
    Gone,
    /// Not opened for 30 days.
    Unused,
    /// Turned off or removed by the person.
    Removed,
}

impl End {
    /// The stored `end_reason` word.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SignedOut => "signed_out",
            Self::Left => "left",
            Self::Revoked => "revoked",
            Self::AccountChanged => "account_changed",
            Self::OtherPerson => "other_person",
            Self::Gone => "gone",
            Self::Unused => "unused",
            Self::Removed => "removed",
        }
    }
}

/// The person's seven switches on one device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Switches {
    /// Needs your approval or an answer.
    pub needs_you: bool,
    /// Failed or stopped.
    pub stopped: bool,
    /// Continued by itself after a usage limit.
    pub resumed: bool,
    /// Finished, for runs over the configured length.
    pub finished: bool,
    /// Reminders and scheduled tasks, at any length.
    pub scheduled: bool,
    /// A model is not working.
    pub model_problem: bool,
    /// Messages between a user and the administrators.
    pub messages: bool,
}

/// The sign-in a device is turned on or opened under: its record key, the account generation
/// and `auth_epoch` it was issued at, and when it ends.
#[derive(Clone, Copy, Debug)]
pub struct SignIn<'a> {
    pub key: &'a str,
    /// Whether the record existed when the caller read it, just before its transaction.
    pub exists: bool,
    pub generation: &'a str,
    pub epoch: Option<i64>,
    pub expires: i64,
}

/// A push address as stored: its digest (the unique lookup), the sealed address, keys and
/// user-agent text, and the push service it belongs to.
#[derive(Clone, Copy, Debug)]
pub struct Address<'a> {
    pub digest: &'a str,
    pub sealed: &'a [u8],
    pub service: &'a str,
    /// The server key the browser subscribed with.
    pub key_id: &'a str,
}

/// One device row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub user_id: String,
    pub service: String,
    pub address_digest: String,
    pub sealed: Vec<u8>,
    pub key_id: String,
    /// The digest of the value turning on handed out to the browser.
    pub proof: String,
    pub on: bool,
    pub end_reason: Option<String>,
    pub ended_at: Option<i64>,
    pub generation: String,
    pub auth_epoch: Option<i64>,
    pub auth_key: String,
    pub auth_expires: i64,
    pub switches: Switches,
    pub created_at: i64,
    pub opened_at: i64,
    pub sent_at: Option<i64>,
    pub last_result: Option<String>,
}

impl Device {
    fn from_row(row: &SqliteRow) -> Self {
        let flag = |name: &str| row.get::<i64, _>(name) != 0;
        Self {
            id: row.get("id"),
            user_id: row.get("user_id"),
            service: row.get("service"),
            address_digest: row.get("address_digest"),
            sealed: row.get("sealed"),
            key_id: row.get("key_id"),
            proof: row.get("proof"),
            on: row.get::<String, _>("status") == "on",
            end_reason: row.get("end_reason"),
            ended_at: row.get("ended_at"),
            generation: row.get("generation"),
            auth_epoch: row.get("auth_epoch"),
            auth_key: row.get("auth_key"),
            auth_expires: row.get("auth_expires"),
            switches: Switches {
                needs_you: flag("needs_you"),
                stopped: flag("stopped"),
                resumed: flag("resumed"),
                finished: flag("finished"),
                scheduled: flag("scheduled"),
                model_problem: flag("model_problem"),
                messages: flag("messages"),
            },
            created_at: row.get("created_at"),
            opened_at: row.get("opened_at"),
            sent_at: row.get("sent_at"),
            last_result: row.get("last_result"),
        }
    }

    /// Whether the person removed it (it never comes back by itself).
    #[must_use]
    pub fn removed(&self) -> bool {
        self.end_reason.as_deref() == Some(End::Removed.as_str())
    }

    /// Whether turning it on again counts as a new device (announced and dated anew): the
    /// person removed it, or it ended because its sign-in was revoked or the account changed.
    #[must_use]
    pub fn returning(&self) -> bool {
        !self.on
            && matches!(
                self.end_reason.as_deref(),
                Some("removed" | "revoked" | "account_changed")
            )
    }
}

/// End every device turned on under the sign-in record `key`, before and again after that record
/// is deleted. A revoked device gets its last message. Returns how many ended.
pub async fn end_sign_in(conn: &mut SqliteConnection, key: &str, end: End) -> Result<u64> {
    let now = i64::try_from(crate::now()).unwrap_or(i64::MAX);
    let ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM push_device WHERE auth_key=? AND status='on'")
            .bind(key)
            .fetch_all(&mut *conn)
            .await?;
    let mut ended = 0;
    for id in ids {
        if end_with_message(&mut *conn, &id, end, now).await? {
            ended += 1;
        }
    }
    Ok(ended)
}

/// End one device (if it is on) and, when it ends as revoked, removed or changed account, queue
/// its last message ([`super::jobs::queue_ending`]). Returns whether it was on.
pub async fn end_with_message(
    conn: &mut SqliteConnection,
    id: &str,
    reason: End,
    now: i64,
) -> Result<bool> {
    let ended = end(&mut *conn, id, reason, now).await?;
    if ended && matches!(reason, End::Revoked | End::Removed | End::AccountChanged) {
        super::jobs::queue_ending(conn, id, reason == End::AccountChanged, now).await?;
    }
    Ok(ended)
}

/// End one device (if it is on). Returns whether it was on.
pub async fn end(conn: &mut SqliteConnection, id: &str, end: End, now: i64) -> Result<bool> {
    Ok(sqlx::query(
        "UPDATE push_device SET status='ended',end_reason=?,ended_at=? WHERE id=? AND status='on'",
    )
    .bind(end.as_str())
    .bind(now)
    .bind(id)
    .execute(conn)
    .await?
    .rows_affected()
        == 1)
}

/// The device `id`, on or ended.
pub async fn get(conn: &mut SqliteConnection, id: &str) -> Result<Option<Device>> {
    Ok(sqlx::query("SELECT * FROM push_device WHERE id=?")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .as_ref()
        .map(Device::from_row))
}

/// The device holding the push address with `digest`.
pub async fn by_address(conn: &mut SqliteConnection, digest: &str) -> Result<Option<Device>> {
    Ok(
        sqlx::query("SELECT * FROM push_device WHERE address_digest=?")
            .bind(digest)
            .fetch_optional(conn)
            .await?
            .as_ref()
            .map(Device::from_row),
    )
}

/// The person's devices the list shows (removed ones are left out), oldest first.
pub async fn list(pool: &SqlitePool, user_id: &str) -> Result<Vec<Device>> {
    Ok(sqlx::query(
        "SELECT * FROM push_device WHERE user_id=? \
         AND NOT(status='ended' AND end_reason='removed') ORDER BY created_at,id",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?
    .iter()
    .map(Device::from_row)
    .collect())
}

/// How many devices the person has on, other than `except`.
async fn others_on(conn: &mut SqliteConnection, user_id: &str, except: &str) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COUNT(*) FROM push_device WHERE user_id=? AND status='on' AND id!=?",
    )
    .bind(user_id)
    .bind(except)
    .fetch_one(conn)
    .await?)
}

/// The answer to turning notifications on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TurnOn {
    /// On; `announce` when this person had no device at this address before (new, or taken
    /// over from another person who used this browser), or had one that was removed or ended
    /// by a revoked sign-in or a changed account.
    On { id: String, announce: bool },
    /// The sign-in record is gone: nothing was written.
    SignedOut,
    /// The person already has [`MAX_DEVICES`] devices on: nothing was written.
    TooMany,
}

/// Give the push address with `digest` to the device `keep` of `user_id`. Another person's
/// device holding it ends as `other_person` (someone else uses that browser now) and is kept
/// under a freed digest, so its owner's list says why it stopped and it can come back when
/// they open the app there again. A second row of the same person is a duplicate of this
/// browser and is deleted.
async fn take_address(
    conn: &mut SqliteConnection,
    digest: &str,
    keep: &str,
    user_id: &str,
    now: i64,
) -> Result<()> {
    sqlx::query(
        "UPDATE push_device SET status='ended',\
         end_reason=CASE WHEN status='on' THEN 'other_person' ELSE end_reason END,\
         ended_at=CASE WHEN status='on' THEN ? ELSE ended_at END,address_digest='ended:'||id \
         WHERE address_digest=? AND id!=? AND user_id!=?",
    )
    .bind(now)
    .bind(digest)
    .bind(keep)
    .bind(user_id)
    .execute(&mut *conn)
    .await?;
    sqlx::query("DELETE FROM push_device WHERE address_digest=? AND id!=?")
        .bind(digest)
        .bind(keep)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Turn notifications on for `user_id` at `address` under `sign_in`, inside the caller's
/// transaction (begun with `BEGIN IMMEDIATE`: it reads before it writes). `new_id` names the
/// row when the person has none at this address; `proof` is the digest of the value handed
/// out to the browser with this answer. Both refusals come before any write, so a refused
/// turn-on changes nothing. Another person's device at the same address ends as
/// `other_person` (the browser now belongs to this person); the person's own row there comes
/// back on with its switches, dated anew when it was removed, revoked or its account changed.
pub async fn turn_on(
    conn: &mut SqliteConnection,
    user_id: &str,
    new_id: &str,
    address: Address<'_>,
    proof: &str,
    sign_in: SignIn<'_>,
    now: i64,
) -> Result<TurnOn> {
    let own = by_address(&mut *conn, address.digest)
        .await?
        .filter(|device| device.user_id == user_id);
    let returning = own.as_ref().is_some_and(Device::returning);
    let fresh = own.is_none();
    let announce = fresh || returning;
    let id = own.map_or_else(|| new_id.to_owned(), |device| device.id);
    if others_on(&mut *conn, user_id, &id).await? >= MAX_DEVICES {
        return Ok(TurnOn::TooMany);
    }
    if !sign_in.exists {
        return Ok(TurnOn::SignedOut);
    }
    if fresh {
        take_address(&mut *conn, address.digest, &id, user_id, now).await?;
        sqlx::query(
            "INSERT INTO push_device(id,user_id,service,address_digest,sealed,key_id,proof,\
             status,generation,auth_epoch,auth_key,auth_expires,created_at,opened_at) \
             VALUES(?,?,?,?,?,?,?,'on',?,?,?,?,?,?)",
        )
        .bind(&id)
        .bind(user_id)
        .bind(address.service)
        .bind(address.digest)
        .bind(address.sealed)
        .bind(address.key_id)
        .bind(proof)
        .bind(sign_in.generation)
        .bind(sign_in.epoch)
        .bind(sign_in.key)
        .bind(sign_in.expires)
        .bind(now)
        .bind(now)
        .execute(&mut *conn)
        .await?;
    } else {
        let renewed = Renewal {
            proof: Some(proof),
            dated: returning,
        };
        refresh(&mut *conn, &id, address, sign_in, renewed, now).await?;
    }
    Ok(TurnOn::On { id, announce })
}

/// What else a refresh renews: a new proof digest, and the date it was turned on.
#[derive(Clone, Copy, Debug, Default)]
struct Renewal<'a> {
    proof: Option<&'a str>,
    dated: bool,
}

/// Put the device `id` on with `address` under `sign_in`.
async fn refresh(
    conn: &mut SqliteConnection,
    id: &str,
    address: Address<'_>,
    sign_in: SignIn<'_>,
    renewal: Renewal<'_>,
    now: i64,
) -> Result<()> {
    sqlx::query(
        "UPDATE push_device SET status='on',end_reason=NULL,ended_at=NULL,service=?,\
         address_digest=?,sealed=?,key_id=?,generation=?,auth_epoch=?,auth_key=?,\
         auth_expires=?,opened_at=?,last_result=NULL,proof=COALESCE(?,proof),\
         created_at=CASE WHEN ? THEN ? ELSE created_at END \
         WHERE id=?",
    )
    .bind(address.service)
    .bind(address.digest)
    .bind(address.sealed)
    .bind(address.key_id)
    .bind(sign_in.generation)
    .bind(sign_in.epoch)
    .bind(sign_in.key)
    .bind(sign_in.expires)
    .bind(now)
    .bind(renewal.proof)
    .bind(renewal.dated)
    .bind(now)
    .bind(id)
    .execute(conn)
    .await?;
    Ok(())
}

/// Replace the proof digest of the device `id`.
async fn set_proof(conn: &mut SqliteConnection, id: &str, proof: &str) -> Result<()> {
    sqlx::query("UPDATE push_device SET proof=? WHERE id=?")
        .bind(proof)
        .bind(id)
        .execute(conn)
        .await?;
    Ok(())
}

/// What the browser should do after the app was opened there. `issued`: the browser proved
/// itself by holding the device's current push address without the proof value (its storage
/// was cleared), so the fresh value goes out with this answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opened {
    /// Notifications are on for this person here.
    On { id: String, issued: bool },
    /// The device belongs to another person: it ended, and the browser closes what it shows.
    Other,
    /// The subscription was made with an older server key: subscribe again, then report.
    Resubscribe { id: String, issued: bool },
    /// Nothing is on here for this person (removed, unknown, no subscription, or a new address
    /// without proof): the browser turns notifications on again, which announces and counts.
    Stopped,
    /// The sign-in record is gone: nothing was written.
    SignedOut,
}

/// The proof a browser gives that it is the one a device was turned on in: the digest of
/// the value it was handed (`given`; `None` when it sent none), and the digest of a new value
/// (`fresh`) to hand out when it proves itself by holding the device's current address.
#[derive(Clone, Copy, Debug)]
pub struct Proof<'a> {
    pub given: Option<&'a str>,
    pub fresh: &'a str,
}

/// End another person's device holding the push address with `digest` (someone else uses
/// that browser now). Only the address counts: a device id alone ends nothing, because every
/// sign-in of its person can read the ids. Returns whether one ended.
pub async fn end_others(
    conn: &mut SqliteConnection,
    user_id: &str,
    digest: &str,
    now: i64,
) -> Result<bool> {
    match by_address(&mut *conn, digest).await? {
        Some(holder) if holder.user_id != user_id => {
            end(conn, &holder.id, End::OtherPerson, now).await
        }
        _ => Ok(false),
    }
}

/// Whether `given` is the digest of the proof value of `device`, compared in constant time.
fn proven(device: &Device, given: Option<&str>) -> bool {
    given.is_some_and(|given| {
        given.len() == device.proof.len()
            && given
                .bytes()
                .zip(device.proof.bytes())
                .fold(0u8, |differ, (a, b)| differ | (a ^ b))
                == 0
    })
}

/// Record that `user_id` opened the app in a browser that remembers the device `device_id`
/// and holds the subscription `address` (`None` when it has none), inside the caller's
/// transaction (begun with `BEGIN IMMEDIATE`). `current_key` is the server key now in use.
/// Nothing is written when the sign-in record is gone.
///
/// Another person's device holding this browser's subscription ends, and nobody is turned on
/// in the same step; a device id alone ends nothing of another person's. The person's own
/// device comes back on unless they removed it (the remembered one, or the one holding the
/// subscription). Moving it to a new address needs `proof`; without it the answer is
/// `stopped`, so the browser has to turn notifications on again, which announces and counts.
#[allow(clippy::too_many_arguments)]
pub async fn opened(
    conn: &mut SqliteConnection,
    user_id: &str,
    device_id: Option<&str>,
    address: Option<Address<'_>>,
    proof: Proof<'_>,
    current_key: &str,
    sign_in: SignIn<'_>,
    now: i64,
) -> Result<Opened> {
    if !sign_in.exists {
        return Ok(Opened::SignedOut);
    }
    if let Some(address) = address {
        if end_others(&mut *conn, user_id, address.digest, now).await? {
            return Ok(Opened::Other);
        }
    }
    let remembered = match device_id {
        Some(id) => get(&mut *conn, id)
            .await?
            .filter(|device| device.user_id == user_id),
        None => None,
    };
    let holder = match address {
        Some(address) => by_address(&mut *conn, address.digest)
            .await?
            .filter(|device| device.user_id == user_id),
        None => None,
    };
    // The person removed the device holding this subscription: it stays removed, whatever
    // device the browser names.
    if holder.as_ref().is_some_and(Device::removed) {
        return Ok(Opened::Stopped);
    }
    let Some(device) = remembered.or(holder) else {
        return Ok(Opened::Stopped);
    };
    if device.removed() {
        return Ok(Opened::Stopped);
    }
    let Some(address) = address else {
        end(&mut *conn, &device.id, End::Gone, now).await?;
        return Ok(Opened::Stopped);
    };
    let proven = proven(&device, proof.given);
    let moving = address.digest != device.address_digest;
    if moving && !proven {
        return Ok(Opened::Stopped);
    }
    let current = address.key_id == current_key;
    if current && !device.on && others_on(&mut *conn, user_id, &device.id).await? >= MAX_DEVICES {
        return Ok(Opened::Stopped);
    }
    // Holding the device's current address is proof enough to be handed a new value (the
    // browser's own storage was cleared).
    let issued = !proven;
    if issued {
        set_proof(&mut *conn, &device.id, proof.fresh).await?;
    }
    if !current {
        return Ok(Opened::Resubscribe {
            id: device.id,
            issued,
        });
    }
    if moving {
        // The browser subscribed again (or another person's device here gave the address up):
        // the address moves to this device.
        take_address(&mut *conn, address.digest, &device.id, user_id, now).await?;
    }
    let renewal = Renewal::default();
    refresh(&mut *conn, &device.id, address, sign_in, renewal, now).await?;
    Ok(Opened::On {
        id: device.id,
        issued,
    })
}

/// Change the switches of the person's device `id`. Returns whether it was theirs.
pub async fn set_switches(
    pool: &SqlitePool,
    user_id: &str,
    id: &str,
    switches: Switches,
) -> Result<bool> {
    Ok(sqlx::query(
        "UPDATE push_device SET needs_you=?,stopped=?,resumed=?,finished=?,scheduled=?,model_problem=?,\
         messages=? \
         WHERE id=? AND user_id=?",
    )
    .bind(switches.needs_you)
    .bind(switches.stopped)
    .bind(switches.resumed)
    .bind(switches.finished)
    .bind(switches.scheduled)
    .bind(switches.model_problem)
    .bind(switches.messages)
    .bind(id)
    .bind(user_id)
    .execute(pool)
    .await?
    .rows_affected()
        == 1)
}

/// Remove the person's device `id`: it ends as `removed` and never comes back by itself; a
/// device that was on gets its last message. Returns whether it was theirs (and not already
/// removed).
pub async fn remove(pool: &SqlitePool, user_id: &str, id: &str, now: i64) -> Result<bool> {
    // Immediate: a transaction that reads first fails at once, instead of waiting, when another
    // writer is busy as it starts to write (#743).
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let was_on: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM push_device WHERE id=? AND user_id=? AND status='on')",
    )
    .bind(id)
    .bind(user_id)
    .fetch_one(&mut *tx)
    .await?;
    let removed = sqlx::query(
        "UPDATE push_device SET status='ended',end_reason='removed',ended_at=? \
         WHERE id=? AND user_id=? AND NOT(status='ended' AND end_reason='removed')",
    )
    .bind(now)
    .bind(id)
    .bind(user_id)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if removed && was_on {
        super::jobs::queue_ending(&mut tx, id, false, now).await?;
    }
    tx.commit().await?;
    Ok(removed)
}

/// End the device at the push address with `digest` (the browser dropped its subscription).
/// Returns whether it was on. Knowing the address is the only proof needed: this can only
/// silence a device. It looks first and writes only when a device there is on, so requests
/// with made-up addresses never take the write lock.
pub async fn stop(pool: &SqlitePool, digest: &str, end: End, now: i64) -> Result<bool> {
    let on: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM push_device WHERE address_digest=? AND status='on')",
    )
    .bind(digest)
    .fetch_one(pool)
    .await?;
    if !on {
        return Ok(false);
    }
    Ok(sqlx::query(
        "UPDATE push_device SET status='ended',end_reason=?,ended_at=? \
         WHERE address_digest=? AND status='on'",
    )
    .bind(end.as_str())
    .bind(now)
    .bind(digest)
    .execute(pool)
    .await?
    .rows_affected()
        == 1)
}

/// Record a send's result on the device: `None` = delivered (clears the last result).
pub async fn record(
    conn: &mut SqliteConnection,
    id: &str,
    failure: Option<&str>,
    now: i64,
) -> Result<()> {
    match failure {
        None => sqlx::query("UPDATE push_device SET sent_at=?,last_result=NULL WHERE id=?")
            .bind(now)
            .bind(id),
        Some(word) => sqlx::query("UPDATE push_device SET last_result=? WHERE id=?")
            .bind(word)
            .bind(id),
    }
    .execute(conn)
    .await?;
    Ok(())
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
