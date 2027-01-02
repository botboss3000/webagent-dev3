//! Mail that belongs to an account change, on its way to the mail outbox.
//!
//! The outbox is in the application database; account records may be in another one, and no
//! transaction covers both. So a mail is stored here, in the transaction of its change, and
//! handed over afterwards ([`Repository::hand_over_mail`]) by the mail sender's pass, which also
//! repeats what a stop left over. Each row has a random name the outbox accepts once, so a
//! repeat never sends a second mail.
//!
//! The sending limits count these rows, inside the same transaction. That covers one group of
//! accounts, so the outbox applies them again to all groups together when it takes a mail over. A row therefore stays for a
//! day after it was handed over, without its content. Mail about a new notification device does
//! not pass here: its device is in the application database, and it has limits of its own.
use anyhow::{bail, Result};
use serde_json::Value;
use sqlx::{Row, SqliteConnection, SqlitePool};
use webagent_notifications::mail::outbox::{self, NewMail, Queued, Staged};
use webagent_notifications::mail::{self, Limits, Settings};

use crate::groups::Due;
use crate::{RecordCodec, Repository};

const TABLE: &str = "mail_stage";
/// The longest window of the sending limits: a row counts, and stays, this long.
const COUNTED_SECONDS: i64 = 86_400;
/// Seconds until a group whose reset requests could not be handled is visited again.
const REQUESTS_AGAIN: i64 = 300;
/// Most rows handed over or deleted at once.
const ROWS: i64 = 100;
/// A test mail not sent within a day is dropped.
const TEST_LIFE_SECONDS: i64 = 86_400;

/// `status`: `queued` and `held` wait to be handed over, `done` is handed over, `failed` can never
/// be: its content does not open.
pub(crate) async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS mail_stage(id INTEGER PRIMARY KEY AUTOINCREMENT,
            stage TEXT NOT NULL UNIQUE,user_id TEXT NOT NULL,kind TEXT NOT NULL,
            to_lookup BLOB NOT NULL,created_at INTEGER NOT NULL,expires_at INTEGER NOT NULL,
            status TEXT NOT NULL,content BLOB);
        CREATE INDEX IF NOT EXISTS mail_stage_waiting ON mail_stage(id) WHERE status!='done';
        CREATE INDEX IF NOT EXISTS mail_stage_created ON mail_stage(created_at);
        CREATE INDEX IF NOT EXISTS mail_stage_to ON mail_stage(to_lookup,created_at);",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// [`outbox::admits`] for a mail stored with [`store`].
pub(crate) async fn admits(
    conn: &mut SqliteConnection,
    limits: &Limits,
    kind: &str,
    to_lookup: &[u8],
    now: i64,
) -> Result<bool> {
    outbox::admits(conn, TABLE, limits, kind, to_lookup, now).await
}

/// Stores `mail` inside the caller's write transaction. When a limit is reached only the fact is
/// stored, without content, for the administrator's count.
pub(crate) async fn store(
    conn: &mut SqliteConnection,
    limits: &Limits,
    mail: NewMail<'_>,
    now: i64,
) -> Result<Queued> {
    if !outbox::KINDS.contains(&mail.kind)
        || outbox::DEVICE_MAILS.contains(&mail.kind)
        || mail.to_lookup.is_empty()
    {
        bail!("Unsupported mail");
    }
    let held = !admits(conn, limits, mail.kind, mail.to_lookup, now).await?;
    let (status, content) = if held {
        ("held", None)
    } else {
        ("queued", Some(mail.content))
    };
    sqlx::query(
        "INSERT INTO mail_stage(stage,user_id,kind,to_lookup,created_at,expires_at,status,content)
        VALUES(?,?,?,?,?,?,?,?)",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(mail.user_id)
    .bind(mail.kind)
    .bind(mail.to_lookup)
    .bind(now)
    .bind(mail.expires_at)
    .bind(status)
    .bind(content)
    .execute(conn)
    .await?;
    Ok(if held { Queued::Held } else { Queued::Queued })
}

impl<C: RecordCodec> Repository<'_, C> {
    /// [`store`] for a mail of this repository's accounts, whose group the sender then visits.
    pub(crate) async fn store_mail(
        &self,
        conn: &mut SqliteConnection,
        limits: &Limits,
        mail: NewMail<'_>,
        now: i64,
    ) -> Result<Queued> {
        let queued = store(conn, limits, mail, now).await?;
        self.expect_work(Due::Mail, now).await?;
        Ok(queued)
    }

    /// The limits the outbox applies, also while mail is not completely set up. `None` without
    /// any readable settings, when no mail is sent either.
    fn outbox_limits(&self) -> Option<Limits> {
        let live = || {
            if cfg!(test) {
                None
            } else {
                Settings::live().ok()
            }
        };
        self.mail
            .clone()
            .or_else(live)
            .map(|settings| settings.limits)
    }

    /// When the sender visits a client group again that nothing new happens in: soon while reset
    /// requests wait for mail to be set up, once the counted rows are old enough to go, or never.
    pub async fn next_mail_visit(&self, now: i64) -> Result<Option<i64>> {
        let (requests, newest): (bool, Option<i64>) = sqlx::query_as(
            "SELECT EXISTS(SELECT 1 FROM password_reset_requests),
            (SELECT MAX(created_at) FROM mail_stage)",
        )
        .fetch_one(self.accounts)
        .await?;
        Ok(if requests {
            Some(now + REQUESTS_AGAIN)
        } else {
            newest.map(|at| (at + COUNTED_SECONDS).max(now + REQUESTS_AGAIN))
        })
    }

    /// Hands every waiting mail to the outbox, oldest first; returns how many. Safe to repeat
    /// and to run twice at once.
    pub async fn hand_over_mail(&self, now: i64) -> Result<usize> {
        let mut handed = 0;
        let limits = self.outbox_limits();
        loop {
            // The write lock first: a sender woken just before an account change is committed
            // waits here for it, instead of finding nothing.
            let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
            sqlx::query(
                "DELETE FROM mail_stage WHERE id IN (SELECT id FROM mail_stage
                WHERE created_at<=? AND status IN ('done','failed') LIMIT ?)",
            )
            .bind(now - COUNTED_SECONDS)
            .bind(ROWS)
            .execute(&mut *tx)
            .await?;
            let rows = sqlx::query(
                "SELECT * FROM mail_stage WHERE status!='done' AND status!='failed'
                ORDER BY id LIMIT ?",
            )
            .bind(ROWS)
            .fetch_all(&mut *tx)
            .await?;
            tx.commit().await?;
            if rows.is_empty() {
                return Ok(handed);
            }
            for row in rows {
                let id: i64 = row.try_get("id")?;
                let held = row.try_get::<&str, _>("status")? == "held";
                // Stored with the accounts' key; the outbox is read with the installation's.
                let content = match row.try_get::<Option<Vec<u8>>, _>("content")? {
                    Some(stored) => match self.unseal(&stored) {
                        Ok(message) => Some(self.seal_app(&message)?),
                        Err(error) => {
                            tracing::error!(%error, mail = id, "A stored mail cannot be opened");
                            // Its content stays for its day: the fault may be ours.
                            sqlx::query("UPDATE mail_stage SET status='failed' WHERE id=?")
                                .bind(id)
                                .execute(self.accounts)
                                .await?;
                            continue;
                        }
                    },
                    None => None,
                };
                let mail = Staged {
                    stage: row.try_get("stage")?,
                    user_id: row.try_get("user_id")?,
                    kind: row.try_get("kind")?,
                    to_lookup: row.try_get("to_lookup")?,
                    created_at: row.try_get("created_at")?,
                    expires_at: row.try_get("expires_at")?,
                    held,
                    content,
                };
                outbox::take_over(self.app_pool, limits.as_ref(), &mail, now).await?;
                // A held mail counts toward nothing, so its row has no more use.
                let done = if held {
                    "DELETE FROM mail_stage WHERE id=?"
                } else {
                    "UPDATE mail_stage SET status='done',content=NULL WHERE id=?"
                };
                sqlx::query(done).bind(id).execute(self.accounts).await?;
                handed += 1;
            }
        }
    }

    /// Stores the administrator's fixed-text test mail to `to`; wake the sender afterwards.
    pub async fn queue_test_mail(
        &self,
        limits: &Limits,
        user_id: &str,
        to: &str,
        now: i64,
    ) -> Result<Queued> {
        let to_lookup = self.address_lookup(to).await?;
        let message: Value = mail::test_message(to).to_value();
        let content = self.seal(&message)?;
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        let queued = self
            .store_mail(
                &mut tx,
                limits,
                NewMail {
                    user_id,
                    kind: "test",
                    to_lookup: &to_lookup,
                    expires_at: now + TEST_LIFE_SECONDS,
                    content,
                },
                now,
            )
            .await?;
        tx.commit().await?;
        Ok(queued)
    }
}
