//! Push jobs for messages between a user and the administrators (docs/app-messages.md): one job
//! per message for each device of the people it is for, queued in the message's own transaction.
//! The job names the conversation (`target`) and, in its event id, the message, so the sender can
//! check that it is still unread.
use anyhow::Result;
use sqlx::{SqliteConnection, SqlitePool};

/// Seconds a message waits before it goes to a device. Whoever has the conversation open reads it
/// within the minute the page takes to look again, and then nothing is sent.
pub const WAIT: i64 = 75;

const EVENT: &str = "message:";

/// The deduplication key of message `number`.
#[must_use]
pub fn event_id(number: i64) -> String {
    format!("{EVENT}{number}")
}

/// The message an event id names.
#[must_use]
pub fn number_of(event_id: &str) -> Option<i64> {
    event_id.strip_prefix(EVENT)?.parse().ok()
}

/// The browser place (tag) of a conversation: a newer message replaces the one shown.
#[must_use]
pub fn place(conversation: &str) -> String {
    format!("message:{conversation}")
}

/// The people with a device that takes message notifications.
pub async fn listeners(pool: &SqlitePool) -> Result<Vec<String>> {
    super::jobs::message_listeners(pool).await
}

/// Queue message `number` of `conversation`, written at `at`, for each device of `person` that is
/// on and has the Messages switch on. The caller wakes the sender ([`super::jobs::wake`]) after
/// its commit. Returns how many jobs were queued.
pub async fn enqueue(
    conn: &mut SqliteConnection,
    person: &str,
    conversation: &str,
    number: i64,
    at: i64,
) -> Result<u64> {
    super::jobs::enqueue_message(conn, person, conversation, number, at).await
}
