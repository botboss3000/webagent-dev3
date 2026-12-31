//! Announcements: one text from the administrators to everybody or to the people on one plan
//! (docs/app-messages.md). The only reader and writer of `app_announcement` and
//! `app_announcement_recipient`. Who gets one is fixed when it is sent: a later account or plan
//! change adds and removes nobody.
use crate::store::{
    self, seconds, within, Opening, Post, Posted, Refusal, Side, Written, ANNOUNCEMENT, DAY,
    MAX_REFERENCE, MAX_SUBJECT, MAX_TEXT,
};
use crate::Settings;
use anyhow::Result;
use serde_json::{json, Value};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use std::collections::{BTreeMap, HashSet};
use webagent_access::{Principal, Role};
use webagent_accounts_host::AccountsStore;
use webagent_host_core::StoreCore;

/// Most announcements one list shows, newest first.
const LISTED: i64 = 50;

/// The new announcement.
#[derive(Clone, Copy, Debug)]
pub struct Draft<'a> {
    /// The plan whose people get it; `None`: everybody.
    pub tier: Option<&'a str>,
    /// The administrator who writes it, and gets none.
    pub author: &'a str,
    pub subject: &'a str,
    pub text: &'a str,
    pub reference: &'a str,
}

/// What sending did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sent {
    /// The announcement's number and how many people it went to.
    To(i64, i64),
    /// Nobody is on that plan, so nothing was stored.
    Nobody,
}

/// An announcement as one of its recipients sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Received {
    pub number: i64,
    pub subject: String,
    pub text: String,
    pub created_at: i64,
    pub unread: bool,
    /// The conversation the recipient's answer opened.
    pub conversation: Option<String>,
}

/// An announcement as the administrators see it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Announced {
    pub number: i64,
    pub tier: Option<String>,
    pub author: String,
    pub subject: String,
    pub text: String,
    pub created_at: i64,
    pub people: i64,
    pub read: i64,
    pub answers: i64,
}

/// The newest unread announcement, for the pop-up in the open app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewestAnnouncement {
    pub number: i64,
    pub subject: String,
}

/// Every app user with their plan: active accounts that are no guest and no test account. An account
/// that cannot be read is left out, so the others still get theirs.
async fn app_users(store: &StoreCore) -> Result<Vec<Principal>> {
    let accounts = store.accounts_repository();
    // Guests can be many, and their plain columns already say so.
    let guests: HashSet<String> = accounts.guest_ids().await?.into_iter().collect();
    let mut users = Vec::new();
    for id in accounts.all_user_ids().await? {
        if guests.contains(&id) {
            continue;
        }
        let account = match store.account_by_id(&id).await {
            Ok(account) => account,
            Err(error) => {
                tracing::warn!(%error, "announcements: an account could not be read; left out");
                continue;
            }
        };
        let user = account.and_then(|account| Principal::from_account(&account).ok());
        if let Some(user) = user {
            if user.active() && user.role != Role::Guest && !user.test_account {
                users.push(user);
            }
        }
    }
    Ok(users)
}

/// How many people each plan has now, without `writer`; an announcement to everybody goes to all
/// of them.
pub async fn audience(store: &StoreCore, writer: &str) -> Result<BTreeMap<String, usize>> {
    let mut people = BTreeMap::new();
    for user in app_users(store).await? {
        if user.user_id != writer {
            *people.entry(user.tier_id).or_default() += 1;
        }
    }
    Ok(people)
}

/// Sends an announcement. Repeated with the same reference and content it answers with the one sent
/// then, to the people of that moment.
pub async fn send(store: &StoreCore, draft: &Draft<'_>, now: u64) -> Written<Sent> {
    if draft.reference.is_empty() || draft.reference.len() > MAX_REFERENCE {
        return Ok(Err(Refusal::Invalid));
    }
    let (subject, text) = match (
        within(draft.subject, MAX_SUBJECT),
        within(draft.text, MAX_TEXT),
    ) {
        (Ok(subject), Ok(text)) => (subject, text),
        _ => return Ok(Err(Refusal::Invalid)),
    };
    let body = json!({"subject": subject, "text": text});
    let users: Vec<String> = app_users(store)
        .await?
        .into_iter()
        .filter(|user| user.user_id != draft.author)
        .filter(|user| draft.tier.is_none_or(|tier| tier == user.tier_id))
        .map(|user| user.user_id)
        .collect();
    let mut tx = store.app_pool.begin_with("BEGIN IMMEDIATE").await?;
    let there = sqlx::query(
        "SELECT number,tier,body,(SELECT count(*) FROM app_announcement_recipient r
            WHERE r.announcement=number) AS people FROM app_announcement WHERE reference=?",
    )
    .bind(draft.reference)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(row) = there {
        let same = store.unseal(row.get("body"))? == body
            && row.get::<Option<String>, _>("tier").as_deref() == draft.tier;
        return Ok(if same {
            Ok(Sent::To(row.get("number"), row.get("people")))
        } else {
            Err(Refusal::ReferenceUsed)
        });
    }
    if users.is_empty() {
        return Ok(Ok(Sent::Nobody));
    }
    let number: i64 = sqlx::query_scalar(
        "INSERT INTO app_announcement(tier,author,reference,created_at,body) VALUES(?,?,?,?,?) \
         RETURNING number",
    )
    .bind(draft.tier)
    .bind(draft.author)
    .bind(draft.reference)
    .bind(seconds(now))
    .bind(store.seal(&body)?)
    .fetch_one(&mut *tx)
    .await?;
    let done = sqlx::query(
        "INSERT INTO app_announcement_recipient(announcement,user_id) \
         SELECT ?,value FROM json_each(?)",
    )
    .bind(number)
    .bind(serde_json::to_string(&users)?)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    let people = i64::try_from(done.rows_affected())?;
    Ok(Ok(Sent::To(number, people)))
}

/// What everybody was told, for the administrators, newest first.
pub async fn listed(store: &StoreCore) -> Result<Vec<Announced>> {
    let rows = sqlx::query(
        "SELECT a.number,a.tier,a.author,a.created_at,a.body,
            (SELECT count(*) FROM app_announcement_recipient r
                WHERE r.announcement=a.number) AS people,
            (SELECT count(*) FROM app_announcement_recipient r
                WHERE r.announcement=a.number AND r.read_at IS NOT NULL) AS been_read,
            (SELECT count(*) FROM app_conversation c WHERE c.source_type=?
                AND c.source_id=CAST(a.number AS TEXT)) AS answers
        FROM app_announcement a ORDER BY a.number DESC LIMIT ?",
    )
    .bind(ANNOUNCEMENT)
    .bind(LISTED)
    .fetch_all(&store.app_pool)
    .await?;
    rows.iter()
        .map(|row| {
            let body = store.unseal(row.get("body"))?;
            Ok(Announced {
                number: row.get("number"),
                tier: row.get("tier"),
                author: row.get("author"),
                subject: words(&body, "subject"),
                text: words(&body, "text"),
                created_at: row.get("created_at"),
                people: row.get("people"),
                read: row.get("been_read"),
                answers: row.get("answers"),
            })
        })
        .collect()
}

fn words(body: &Value, key: &str) -> String {
    body[key].as_str().unwrap_or_default().into()
}

const RECEIVED: &str = "SELECT a.number,a.created_at,a.body,r.read_at IS NULL AS unread,
    (SELECT c.id FROM app_conversation c WHERE c.user_id=r.user_id AND c.source_type='announcement'
        AND c.source_id=CAST(a.number AS TEXT) ORDER BY c.created_at DESC LIMIT 1) AS conversation
    FROM app_announcement_recipient r JOIN app_announcement a ON a.number=r.announcement
    WHERE r.user_id=?";

fn received(store: &StoreCore, row: &SqliteRow) -> Result<Received> {
    let body = store.unseal(row.get("body"))?;
    Ok(Received {
        number: row.get("number"),
        subject: words(&body, "subject"),
        text: words(&body, "text"),
        created_at: row.get("created_at"),
        unread: row.get("unread"),
        conversation: row.get("conversation"),
    })
}

/// What `user` was sent: what they have not opened first, then newest first. So everything that
/// [`unread`] counts can be reached, however many there are.
pub async fn of_user(store: &StoreCore, user: &str) -> Result<Vec<Received>> {
    let rows = sqlx::query(&format!(
        "{RECEIVED} ORDER BY r.read_at IS NOT NULL, a.number DESC LIMIT ?"
    ))
    .bind(user)
    .bind(LISTED)
    .fetch_all(&store.app_pool)
    .await?;
    rows.iter().map(|row| received(store, row)).collect()
}

/// Announcement `number` when `user` was sent it.
pub async fn one_of_user(store: &StoreCore, user: &str, number: i64) -> Result<Option<Received>> {
    sqlx::query(&format!("{RECEIVED} AND a.number=?"))
        .bind(user)
        .bind(number)
        .fetch_optional(&store.app_pool)
        .await?
        .map(|row| received(store, &row))
        .transpose()
}

/// Remembers when `user` first opened it. False when they were not sent it.
pub async fn mark_read(pool: &SqlitePool, user: &str, number: i64, now: u64) -> Result<bool> {
    let done = sqlx::query(
        "UPDATE app_announcement_recipient SET read_at=coalesce(read_at,?) \
         WHERE announcement=? AND user_id=?",
    )
    .bind(seconds(now))
    .bind(number)
    .bind(user)
    .execute(pool)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// A recipient's answer: opens their own conversation about the announcement, or adds to it when
/// there is one. It counts against the day's messages, not against the conversations they start.
pub async fn answer(
    store: &StoreCore,
    user: &str,
    number: i64,
    (text, reference): (&str, &str),
    limits: &Settings,
    now: u64,
) -> Written<Posted> {
    let Some(about) = one_of_user(store, user, number).await? else {
        return Ok(Err(Refusal::NotFound));
    };
    let message = Post {
        side: Side::User,
        author: Some(user),
        text,
        answer_needed: false,
        reference,
    };
    match about.conversation {
        Some(conversation) => store::post(store, &conversation, &message, limits, now).await,
        None => {
            let opening = Opening {
                user,
                source_type: ANNOUNCEMENT,
                source_id: &number.to_string(),
                subject: &about.subject,
            };
            store::open(store, &opening, &message, limits, now).await
        }
    }
}

/// How many announcements `user` has not opened, and the newest of them.
pub async fn unread(store: &StoreCore, user: &str) -> Result<(i64, Option<NewestAnnouncement>)> {
    let count = sqlx::query_scalar(
        "SELECT count(*) FROM app_announcement_recipient WHERE user_id=? AND read_at IS NULL",
    )
    .bind(user)
    .fetch_one(&store.app_pool)
    .await?;
    let row = sqlx::query(&format!(
        "{RECEIVED} AND r.read_at IS NULL ORDER BY a.number DESC LIMIT 1"
    ))
    .bind(user)
    .fetch_optional(&store.app_pool)
    .await?;
    let newest = row
        .map(|row| received(store, &row))
        .transpose()?
        .map(|newest| NewestAnnouncement {
            number: newest.number,
            subject: newest.subject,
        });
    Ok((count, newest))
}

/// Deletes announcements sent more than `days` ago; the conversations they led to stay.
pub async fn prune(pool: &SqlitePool, days: u32, now: u64) -> Result<u64> {
    let before = seconds(now.saturating_sub(u64::from(days) * DAY));
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    // The recipients go first, whether or not the connection enforces foreign keys.
    sqlx::query(
        "DELETE FROM app_announcement_recipient WHERE announcement IN \
         (SELECT number FROM app_announcement WHERE created_at<?)",
    )
    .bind(before)
    .execute(&mut *tx)
    .await?;
    let done = sqlx::query("DELETE FROM app_announcement WHERE created_at<?")
        .bind(before)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(done.rows_affected())
}

#[cfg(test)]
#[path = "announcements_tests.rs"]
mod tests;
