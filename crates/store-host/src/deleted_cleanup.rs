//! Clean-up of the copies of the Main Notes that permanently deleted chats left behind until
//! 2026-12-25 (#641). A deletion now takes the chat's copy with it, so what is left here are
//! older ones, or one a step still running at the deletion wrote again. The deletion marker and
//! the receipt of the delete request always stay. Settings: `deleted_sessions` in
//! `config/storage/storage-settings.json`; docs: `docs/storage-limits.md`.
//! Counting reads outside the account's lock; erasing takes it for one chat at a time, and each
//! chat is one transaction, so a stop at any point leaves whole chats only.
use super::*;
use crate::session::ChatSessionStoreExt;
use sqlx::SqliteConnection;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use webagent_storage::settings::DeletedCleanup;

const DAY: i64 = 86_400;
/// Each process counts an account this often: shorter than the daily visit of every account, so
/// a visit a little early still counts.
const COUNT_INTERVAL: Duration = Duration::from_secs(20 * 3_600);
const DELETE_RECEIPT: &str = "receipt:session:delete";
const NOTES: &str = "session_main_notes:";
/// Copies of erased records, sealed as they were, and how many chats were cleaned per day.
/// Made by the first erase.
const TABLES: [&str; 2] = [
    "CREATE TABLE IF NOT EXISTS deleted_chat_copies(key TEXT PRIMARY KEY,
        value BLOB NOT NULL, erased_at INTEGER NOT NULL)",
    "CREATE TABLE IF NOT EXISTS deleted_chat_days(day INTEGER PRIMARY KEY,
        erased INTEGER NOT NULL)",
];

/// Whether a deleted chat's notes copy may go, and if not, why it stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Due,
    /// No deleted chat, or deleted within the retention time.
    NotDue,
    /// The marker names actions with an unknown outcome.
    UnknownEffects,
    /// A chat that still exists names this one as its parent.
    ParentInUse,
    /// Went with its parent chat; who deleted that one can no longer be told.
    WithParent,
    /// Deleted with its agent, by an expiry or by a storage clean-up, or without a receipt.
    NotByOwner,
}

/// One account's numbers; no ids and no content.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Leftovers {
    /// Chats marked deleted, with or without a copy.
    pub deleted: u64,
    /// Copies past the retention time and free to go, and their size.
    pub due: u64,
    pub bytes: u64,
    /// Copies that stay, by reason.
    pub not_due: u64,
    pub unknown_effects: u64,
    pub parent_in_use: u64,
    pub with_parent: u64,
    pub not_by_owner: u64,
}

fn last_counts() -> &'static Mutex<HashMap<String, Instant>> {
    static COUNTS: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    COUNTS.get_or_init(Default::default)
}

/// Ids of the chats that have a copy of the Main Notes, whatever their status.
fn chats_with_copy<'a>(
    connection: &'a mut SqliteConnection,
) -> impl Future<Output = Result<HashSet<String>>> + Send + 'a {
    async move {
        let keys: Vec<String> = sqlx::query_scalar("SELECT key FROM docs WHERE key>=? AND key<?")
            .bind(NOTES)
            .bind(format!("{NOTES}{}", char::MAX))
            .fetch_all(connection)
            .await?;
        Ok(keys
            .into_iter()
            .filter_map(|key| key.strip_prefix(NOTES).map(str::to_owned))
            .collect())
    }
}

fn has_tables<'a>(
    connection: &'a mut SqliteConnection,
) -> impl Future<Output = Result<bool>> + Send + 'a {
    async move {
        let tables: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='deleted_chat_copies'",
        )
        .fetch_one(connection)
        .await?;
        Ok(tables == 1)
    }
}

/// Each future is checked to be `Send` here, not by the background worker that awaits them all.
pub trait DeletedCleanupStoreExt {
    /// Returns the numbers when this pass counted.
    fn clean_deleted_chats_when_due(
        &self,
        now: i64,
    ) -> impl Future<Output = Result<Option<Leftovers>>> + Send;
    fn count_deleted_leftovers(
        &self,
        retention_days: u64,
        now: i64,
    ) -> impl Future<Output = Result<Leftovers>> + Send;
    fn erase_deleted_leftovers(
        &self,
        settings: impl Fn() -> DeletedCleanup + Send,
        now: i64,
    ) -> impl Future<Output = Result<u64>> + Send;
    fn bring_back_deleted_leftovers(&self) -> impl Future<Output = Result<u64>> + Send;
    fn deleted_verdict(
        &self,
        connection: &mut SqliteConnection,
        sid: &str,
        parents: &HashSet<String>,
        cutoff: i64,
    ) -> impl Future<Output = Result<Verdict>> + Send;
    fn erase_deleted_chat(
        &self,
        sid: &str,
        settings: &DeletedCleanup,
        now: i64,
    ) -> impl Future<Output = Result<Erased>> + Send;
}

/// What one erase did: the chat went, it stays, or the day's limit is reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Erased {
    Yes,
    Kept(Verdict),
    DayFull,
}

/// Ids of the chats that a chat not deleted names as its parent.
fn parents_in_use(facts: &[webagent_storage::revisions::SessionFacts]) -> HashSet<String> {
    facts
        .iter()
        .filter(|fact| fact.status.as_deref() != Some("deleted"))
        .filter_map(|fact| fact.parent_id.clone())
        .collect()
}

fn cutoff(retention_days: u64, now: i64) -> i64 {
    now.saturating_sub(i64::try_from(retention_days.saturating_mul(DAY as u64)).unwrap_or(i64::MAX))
}

impl DeletedCleanupStoreExt for Store {
    /// The account's part of the background pass, by the live settings; missing or invalid
    /// settings do nothing.
    async fn clean_deleted_chats_when_due(&self, now: i64) -> Result<Option<Leftovers>> {
        let live =
            || webagent_storage::settings::current_deleted_cleanup(&self.root).unwrap_or_default();
        let settings = live();
        if settings.bring_back {
            let records = self.bring_back_deleted_leftovers().await?;
            if records > 0 {
                tracing::info!(
                    records,
                    "Main Notes copies of long-deleted chats brought back"
                );
            }
        } else if settings.erase {
            let chats = self.erase_deleted_leftovers(live, now).await?;
            if chats > 0 {
                tracing::info!(chats, "Main Notes copies of long-deleted chats erased");
            }
        }
        if !settings.count {
            return Ok(None);
        }
        let account = format!("{}:{}", self.root.display(), self.user_id);
        {
            let counts = last_counts().lock().unwrap_or_else(|e| e.into_inner());
            if counts
                .get(&account)
                .is_some_and(|at| at.elapsed() < COUNT_INTERVAL)
            {
                return Ok(None);
            }
        }
        let found = self
            .count_deleted_leftovers(settings.retention_days, now)
            .await?;
        // After the count, so a failed one is tried again.
        last_counts()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(account, Instant::now());
        // Also when there is nothing: one line per account shows whether all were counted.
        tracing::info!(
            process = std::process::id(),
            deleted = found.deleted,
            due = found.due,
            bytes = found.bytes,
            kept_not_due = found.not_due,
            kept_unknown_effects = found.unknown_effects,
            kept_parent_in_use = found.parent_in_use,
            kept_with_parent = found.with_parent,
            kept_not_by_owner = found.not_by_owner,
            "Main Notes copies of long-deleted chats counted"
        );
        Ok(Some(found))
    }

    /// Counts by the same rule the erase uses. Changes no chat record.
    async fn count_deleted_leftovers(&self, retention_days: u64, now: i64) -> Result<Leftovers> {
        let Some(facts) = self.session_facts().await else {
            return Err(anyhow!("The chats' states could not be read"));
        };
        let parents = parents_in_use(&facts);
        let cutoff = cutoff(retention_days, now);
        let mut found = Leftovers::default();
        let deleted: Vec<String> = facts
            .into_iter()
            .filter(|f| f.status.as_deref() == Some("deleted"))
            .map(|f| f.id)
            .collect();
        found.deleted = deleted.len() as u64;
        let copies = {
            let mut connection = self.pool.acquire().await?;
            chats_with_copy(&mut connection).await?
        };
        for sid in deleted.iter().filter(|sid| copies.contains(*sid)) {
            // One chat per connection use: a one-wide account pool serves others in between.
            let mut connection = self.pool.acquire().await?;
            let verdict = self
                .deleted_verdict(&mut connection, sid, &parents, cutoff)
                .await?;
            match verdict {
                Verdict::Due => found.due += 1,
                Verdict::NotDue => found.not_due += 1,
                Verdict::UnknownEffects => found.unknown_effects += 1,
                Verdict::ParentInUse => found.parent_in_use += 1,
                Verdict::WithParent => found.with_parent += 1,
                Verdict::NotByOwner => found.not_by_owner += 1,
            }
            if verdict == Verdict::Due {
                let bytes: Option<i64> =
                    sqlx::query_scalar("SELECT LENGTH(value) FROM docs WHERE key=?")
                        .bind(format!("{NOTES}{sid}"))
                        .fetch_optional(&mut *connection)
                        .await?;
                found.bytes += bytes.unwrap_or(0).unsigned_abs();
            }
            drop(connection);
            tokio::task::yield_now().await;
        }
        Ok(found)
    }

    /// Drops copies past their time, then erases due leftovers up to the pass and day limits.
    /// `settings` is read again before every chat, so switching it off stops the pass.
    async fn erase_deleted_leftovers(
        &self,
        settings: impl Fn() -> DeletedCleanup + Send,
        now: i64,
    ) -> Result<u64> {
        let first = settings();
        if !first.erase || first.bring_back {
            return Ok(0);
        }
        let Some(facts) = self.session_facts().await else {
            return Err(anyhow!("The chats' states could not be read"));
        };
        let past = cutoff(first.retention_days, now);
        let parents = parents_in_use(&facts);
        let copies = {
            let mut connection = self.pool.acquire().await?;
            chats_with_copy(&mut connection).await?
        };
        let old: Vec<String> = facts
            .into_iter()
            .filter(|f| {
                f.status.as_deref() == Some("deleted")
                    && f.deleted_since.is_some_and(|at| at <= past)
                    && copies.contains(&f.id)
            })
            .map(|f| f.id)
            .collect();
        let made = {
            let mut connection = self.pool.acquire().await?;
            has_tables(&mut connection).await?
        };
        if !made && old.is_empty() {
            return Ok(0);
        }
        {
            let _guard = self.context_gate.write().await;
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            for table in TABLES {
                sqlx::query(table).execute(&mut *tx).await?;
            }
            sqlx::query("DELETE FROM deleted_chat_copies WHERE erased_at<?")
                .bind(cutoff(first.copy_days, now))
                .execute(&mut *tx)
                .await?;
            sqlx::query("DELETE FROM deleted_chat_days WHERE day<?")
                .bind(now / DAY)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
        }
        let mut erased = 0;
        for sid in &old {
            let current = settings();
            if erased >= current.erase_per_pass || !current.erase || current.bring_back {
                break;
            }
            // Decided first without the lock, so chats that stay never take it.
            let verdict = {
                let mut connection = self.pool.acquire().await?;
                self.deleted_verdict(&mut connection, sid, &parents, past)
                    .await?
            };
            if verdict != Verdict::Due {
                continue;
            }
            match self.erase_deleted_chat(sid, &current, now).await? {
                Erased::Yes => erased += 1,
                Erased::Kept(_) => {}
                Erased::DayFull => break,
            }
            tokio::task::yield_now().await;
        }
        Ok(erased)
    }

    /// One chat's copy of the Main Notes, decided and erased in one write transaction that keeps
    /// it in `deleted_chat_copies`. Nothing else of the chat is touched.
    async fn erase_deleted_chat(
        &self,
        sid: &str,
        settings: &DeletedCleanup,
        now: i64,
    ) -> Result<Erased> {
        let _guard = self.context_gate.write().await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "INSERT INTO deleted_chat_days(day,erased) VALUES(?,1)
            ON CONFLICT(day) DO UPDATE SET erased=erased+1",
        )
        .bind(now / DAY)
        .execute(&mut *tx)
        .await?;
        let today: i64 = sqlx::query_scalar("SELECT erased FROM deleted_chat_days WHERE day=?")
            .bind(now / DAY)
            .fetch_one(&mut *tx)
            .await?;
        if today.unsigned_abs() > settings.erase_per_day {
            tx.rollback().await?;
            return Ok(Erased::DayFull);
        }
        let facts =
            webagent_storage::revisions::read_session_facts(&mut tx, |raw| self.unseal(raw), now)
                .await;
        let Some((facts, _)) = facts else {
            tx.rollback().await?;
            return Err(anyhow!("The chats' states could not be read"));
        };
        let verdict = self
            .deleted_verdict(
                &mut tx,
                sid,
                &parents_in_use(&facts),
                cutoff(settings.retention_days, now),
            )
            .await?;
        if verdict != Verdict::Due {
            tx.rollback().await?;
            return Ok(Erased::Kept(verdict));
        }
        let notes = format!("{NOTES}{sid}");
        let kept = sqlx::query(
            "INSERT OR REPLACE INTO deleted_chat_copies(key,value,erased_at)
            SELECT key,value,? FROM docs WHERE key=?",
        )
        .bind(now)
        .bind(&notes)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if kept == 0 {
            // Gone since the pass listed it.
            tx.rollback().await?;
            return Ok(Erased::Kept(Verdict::NotDue));
        }
        sqlx::query("DELETE FROM docs WHERE key=?")
            .bind(&notes)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Erased::Yes)
    }

    /// Puts every kept copy back in one transaction; a record written since wins.
    async fn bring_back_deleted_leftovers(&self) -> Result<u64> {
        let made = {
            let mut connection = self.pool.acquire().await?;
            has_tables(&mut connection).await?
        };
        if !made {
            return Ok(0);
        }
        let _guard = self.context_gate.write().await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let records = sqlx::query(
            "INSERT OR IGNORE INTO docs(key,value) SELECT key,value FROM deleted_chat_copies",
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        sqlx::query("DELETE FROM deleted_chat_copies")
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(records)
    }

    /// The one rule for counting and erasing, decided from the records themselves; the plain
    /// facts only add when a marker without a date was first seen.
    async fn deleted_verdict(
        &self,
        connection: &mut SqliteConnection,
        sid: &str,
        parents: &HashSet<String>,
        cutoff: i64,
    ) -> Result<Verdict> {
        let Some(marker) = self.session_record_in(&mut *connection, sid).await? else {
            return Ok(Verdict::NotDue);
        };
        if marker["status"] != "deleted" {
            return Ok(Verdict::NotDue);
        }
        let seen: Option<i64> =
            sqlx::query_scalar("SELECT deleted_since FROM session_index WHERE session_id=?")
                .bind(sid)
                .fetch_optional(&mut *connection)
                .await?
                .flatten();
        // The later of the two; neither known means it stays.
        if marker["deleted_at"]
            .as_i64()
            .max(seen)
            .is_none_or(|deleted| deleted > cutoff)
        {
            return Ok(Verdict::NotDue);
        }
        let effects = &marker["uncertain_effects"];
        if !(effects.is_null() || effects.as_array().is_some_and(Vec::is_empty)) {
            return Ok(Verdict::UnknownEffects);
        }
        if parents.contains(sid) {
            return Ok(Verdict::ParentInUse);
        }
        let start = format!("{DELETE_RECEIPT}:{sid}:");
        let requests: Vec<String> =
            sqlx::query_scalar("SELECT key FROM docs WHERE key>=? AND key<?")
                .bind(&start)
                .bind(format!("{start}{}", char::MAX))
                .fetch_all(&mut *connection)
                .await?;
        let named = |label: &str| {
            requests
                .iter()
                .any(|key| key[start.len()..].starts_with(label))
        };
        Ok(
            if requests.is_empty() || named("agent-delete") || named("storage-cleanup-") {
                Verdict::NotByOwner
            } else if named("cascade-") {
                Verdict::WithParent
            } else {
                Verdict::Due
            },
        )
    }
}
