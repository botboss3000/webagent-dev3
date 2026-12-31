//! What the people of a shared chat see in the People panel: their messages to each other and the
//! lines about who came and went (docs/shared-conversations.md). It is a table of its own in the
//! chat owner's database, so nothing that reads the chat for a model, a search, a fork or an
//! export can pick it up.
use super::*;
use sqlx::{Sqlite, Transaction};
use webagent_access::chat_people::HistoryFrom;

/// Row kind: somebody joined, left or was removed.
pub(crate) const LINE: &str = "line";
/// Row kind: somebody wrote to the others.
const MESSAGE: &str = "message";

/// A row to add.
pub(crate) struct NewRow<'a> {
    pub(crate) id: &'a str,
    pub(crate) author: &'a str,
    /// `message` or `line`.
    pub(crate) kind: &'a str,
    /// `{"name","text"}` of a message, `{"name","event"}` of a line (with its `"text"` when it
    /// is about staff), with `"guest": true` when a guest wrote it or it is about one; always
    /// stored sealed.
    pub(crate) body: &'a Value,
    pub(crate) created_at: i64,
}

/// Adds a row to the chat's People panel and deletes the oldest beyond the number kept. Its seq.
pub(crate) async fn insert_in(
    store: &Store,
    tx: &mut Transaction<'_, Sqlite>,
    sid: &str,
    row: &NewRow<'_>,
) -> Result<i64> {
    let seq = sqlx::query(
        "INSERT INTO people_messages(id,session_id,author_id,kind,body,created_at) VALUES(?,?,?,?,?,?)",
    )
    .bind(row.id)
    .bind(sid)
    .bind(row.author)
    .bind(row.kind)
    .bind(store.seal(row.body)?)
    .bind(row.created_at)
    .execute(&mut **tx)
    .await?
    .last_insert_rowid();
    let kept = webagent_chat_host_storage::shared_chat::settings().people_messages_kept;
    sqlx::query("DELETE FROM people_messages WHERE session_id=? AND seq<=(SELECT seq FROM people_messages WHERE session_id=? ORDER BY seq DESC LIMIT 1 OFFSET ?)")
        .bind(sid)
        .bind(sid)
        .bind(i64::from(kept))
        .execute(&mut **tx)
        .await?;
    Ok(seq)
}

/// Marks the People rows up to `seq` as read by `user`; the mark never goes back.
pub(crate) async fn mark_read_in(
    tx: &mut Transaction<'_, Sqlite>,
    sid: &str,
    user: &str,
    seq: i64,
) -> Result<()> {
    sqlx::query("INSERT INTO people_reads(session_id,user_id,read_seq) VALUES(?,?,?) ON CONFLICT(session_id,user_id) DO UPDATE SET read_seq=MAX(read_seq,excluded.read_seq)")
        .bind(sid)
        .bind(user)
        .bind(seq)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Drops the read mark of somebody who is no longer in the chat.
pub(crate) async fn forget_reads_in(
    tx: &mut Transaction<'_, Sqlite>,
    sid: &str,
    user: &str,
) -> Result<()> {
    sqlx::query("DELETE FROM people_reads WHERE session_id=? AND user_id=?")
        .bind(sid)
        .bind(user)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// The lowest seq `user` sees of the chat's People panel; `None`: nothing. Somebody who came in
/// with the part from joining sees it from their own newest "joined" line on. When that line is
/// among the oldest ones deleted since, only what is newer than their joining counts.
pub(crate) async fn first_shown(
    store: &Store,
    sid: &str,
    user: &str,
    history: HistoryFrom,
) -> Result<Option<i64>> {
    let at = match history {
        HistoryFrom::Whole => return Ok(Some(0)),
        HistoryFrom::Nothing => return Ok(None),
        HistoryFrom::From { at, .. } => i64::try_from(at)?,
    };
    Ok(sqlx::query_scalar("SELECT COALESCE((SELECT MAX(seq) FROM people_messages WHERE session_id=?1 AND author_id=?2 AND kind='line' AND id GLOB 'participant_joined:*'),(SELECT MIN(seq) FROM people_messages WHERE session_id=?1 AND created_at>?3))")
        .bind(sid)
        .bind(user)
        .bind(at)
        .fetch_one(&store.pool)
        .await?)
}

/// What `user` sees of the panel, with `first` from [`first_shown`]: the seq of its last row
/// (0: none) and how many messages of others they have not read, in one statement.
pub(crate) async fn unread(store: &Store, sid: &str, user: &str, first: i64) -> Result<(i64, i64)> {
    Ok(sqlx::query_as("SELECT (SELECT COALESCE(MAX(seq),0) FROM people_messages WHERE session_id=?1 AND seq>=?3),(SELECT COUNT(*) FROM people_messages WHERE session_id=?1 AND kind='message' AND author_id<>?2 AND seq>=?3 AND seq>COALESCE((SELECT read_seq FROM people_reads WHERE session_id=?1 AND user_id=?2),0))")
        .bind(sid)
        .bind(user)
        .bind(first)
        .fetch_one(&store.pool)
        .await?)
}

/// The newest message of somebody else that `user` has not read, with `first` from
/// [`first_shown`]: its seq and who wrote it. No text.
pub(crate) async fn newest_unread(
    store: &Store,
    sid: &str,
    user: &str,
    first: i64,
) -> Result<Option<(i64, String)>> {
    Ok(sqlx::query_as("SELECT seq,author_id FROM people_messages WHERE session_id=?1 AND kind='message' AND author_id<>?2 AND seq>=?3 AND seq>COALESCE((SELECT read_seq FROM people_reads WHERE session_id=?1 AND user_id=?2),0) ORDER BY seq DESC LIMIT 1")
        .bind(sid)
        .bind(user)
        .bind(first)
        .fetch_optional(&store.pool)
        .await?)
}

/// The seq of the chat's last People row (0: none), for the live updates.
pub(crate) async fn last_seq(store: &Store, sid: &str) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT COALESCE(MAX(seq),0) FROM people_messages WHERE session_id=?")
            .bind(sid)
            .fetch_one(&store.pool)
            .await?,
    )
}

/// Which rows of the panel to read.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Rows {
    Newest,
    After(i64),
    Before(i64),
}

/// At most `limit` rows from `first` on, oldest first, and the seq of the first row this person
/// can reach (0: none).
pub(crate) async fn page(
    store: &Store,
    sid: &str,
    first: i64,
    rows: Rows,
    limit: u32,
) -> Result<(Vec<Value>, i64)> {
    // Inclusive bounds; "after" reads forwards, the other two backwards from the end.
    let (low, high, forwards) = match rows {
        Rows::Newest => (first, i64::MAX, false),
        Rows::After(seq) => (first.max(seq.saturating_add(1)), i64::MAX, true),
        Rows::Before(seq) => (first, seq.saturating_sub(1), false),
    };
    let sql = if forwards {
        "SELECT seq,id,author_id,kind,body,created_at FROM people_messages WHERE session_id=? AND seq>=? AND seq<=? ORDER BY seq LIMIT ?"
    } else {
        "SELECT seq,id,author_id,kind,body,created_at FROM people_messages WHERE session_id=? AND seq>=? AND seq<=? ORDER BY seq DESC LIMIT ?"
    };
    let found: Vec<Stored> = sqlx::query_as(sql)
        .bind(sid)
        .bind(low)
        .bind(high)
        .bind(i64::from(limit))
        .fetch_all(&store.pool)
        .await?;
    let mut shown = found
        .iter()
        .map(|row| shown_row(store, row))
        .collect::<Result<Vec<Value>>>()?;
    if !forwards {
        shown.reverse();
    }
    let first_seq = sqlx::query_scalar(
        "SELECT COALESCE(MIN(seq),0) FROM people_messages WHERE session_id=? AND seq>=?",
    )
    .bind(sid)
    .bind(first)
    .fetch_one(&store.pool)
    .await?;
    Ok((shown, first_seq))
}

/// A stored row: seq, id, author, kind, sealed body, time.
type Stored = (i64, String, String, String, Vec<u8>, i64);

/// The row as the page gets it: name and guest mark as they were when it was written.
fn shown_row(store: &Store, (seq, id, author, kind, body, at): &Stored) -> Result<Value> {
    let body = store.unseal(body)?;
    let mut row = json!({
        "seq": seq,
        "id": id,
        "author_id": author,
        "author_name": body["name"],
        "guest": body["guest"] == true,
        "kind": kind,
        "created_at": at,
    });
    let field = if kind == LINE { "event" } else { "text" };
    row[field] = body[field].clone();
    // A line about staff says it in its own words.
    if kind == LINE && body["text"].is_string() {
        row["text"] = body["text"].clone();
    }
    Ok(row)
}

/// Stores a message of `author` and gives its row. The same request again gives the first row;
/// `None` when it comes with another text.
pub(crate) async fn post(
    store: &Store,
    sid: &str,
    author: &str,
    request: &str,
    body: &Value,
) -> Result<Option<Value>> {
    let id = webagent_configuration::digest(&json!([sid, author, request]));
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let earlier: Option<Stored> = sqlx::query_as(
        "SELECT seq,id,author_id,kind,body,created_at FROM people_messages WHERE id=?",
    )
    .bind(&id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(row) = earlier {
        let row = shown_row(store, &row)?;
        return Ok((row["text"] == body["text"]).then_some(row));
    }
    let created_at = i64::try_from(webagent_host_core::now())?;
    let new = NewRow {
        id: &id,
        author,
        kind: MESSAGE,
        body,
        created_at,
    };
    let seq = insert_in(store, &mut tx, sid, &new).await?;
    tx.commit().await?;
    let stored = (
        seq,
        id,
        author.to_owned(),
        MESSAGE.to_owned(),
        store.seal(body)?,
        created_at,
    );
    shown_row(store, &stored).map(Some)
}

/// Marks what `user` sees up to `seq` as read, never past the chat's last row nor back.
pub(crate) async fn mark_read(store: &Store, sid: &str, user: &str, seq: i64) -> Result<()> {
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let last: i64 =
        sqlx::query_scalar("SELECT COALESCE(MAX(seq),0) FROM people_messages WHERE session_id=?")
            .bind(sid)
            .fetch_one(&mut *tx)
            .await?;
    mark_read_in(&mut tx, sid, user, seq.min(last)).await?;
    tx.commit().await?;
    Ok(())
}
