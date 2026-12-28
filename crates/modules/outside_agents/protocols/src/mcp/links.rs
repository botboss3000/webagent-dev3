//! Which links a client was shown as a question to its person, what it answered, and which tasks
//! ended with the link as text (`outside_task` in `app.db`), so that every request and every
//! restart sees the same. A form shown in place of a link (`forms`) is kept like one. Neither a
//! link nor a word of the person is stored.
use crate::caller::Caller;
use crate::store::millis;
use anyhow::Result;
use serde_json::{json, Value};
use sqlx::SqlitePool;

/// How long a row is kept after its last change, in milliseconds.
const KEPT: i64 = 30 * 86_400_000;
/// Old rows deleted by one insert at most.
const CLEANED: i64 = 500;
/// A form that got no answer for this long, in milliseconds, is shown once more to a client that
/// asks again: clients give up on a question after a minute or two and then drop it. Sooner, the
/// same call is only one sent again, and the form is still in front of the person.
const UNANSWERED: i64 = 60_000;
/// What the name of a form ends with when it is shown the second time.
const AGAIN: &str = ":again";

/// Make the table. It goes with the line of its connection, like the asks.
pub(crate) async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS outside_task(
            request_id TEXT PRIMARY KEY,
            line_id TEXT NOT NULL,
            links_shown INTEGER NOT NULL,
            asked TEXT,
            link TEXT,
            answered TEXT CHECK(answered IN ('accept','cancel','decline')),
            ended_as_text INTEGER NOT NULL DEFAULT 0,
            updated_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS outside_task_old ON outside_task(updated_at);
        CREATE TRIGGER IF NOT EXISTS outside_task_line_gone
        AFTER DELETE ON outside_connections
        WHEN NOT EXISTS(SELECT 1 FROM outside_connections WHERE line_id=OLD.line_id)
        BEGIN
            DELETE FROM outside_task WHERE line_id=OLD.line_id;
        END;
        CREATE TRIGGER IF NOT EXISTS outside_task_ask_gone
        AFTER DELETE ON outside_ask
        BEGIN
            DELETE FROM outside_task WHERE request_id=OLD.id;
        END;",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// What a client says its person did with the question. For a link none of these decides
/// anything: that is done in the app alone.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Action {
    /// They agreed to open the link, or filled in the form.
    Accept,
    /// Also what clients answer that cannot show the question.
    Cancel,
    Decline,
}

impl Action {
    fn as_str(self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::Cancel => "cancel",
            Self::Decline => "decline",
        }
    }

    fn of(response: &Value) -> Option<Self> {
        [Self::Accept, Self::Cancel, Self::Decline]
            .into_iter()
            .find(|action| response["action"] == action.as_str())
    }
}

/// The client's answer to the question it was shown last.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Answered {
    number: i64,
    /// The request to the person that the question was for.
    pub asked: String,
    /// The digest of the link, or the name of the form, the same both times it is shown.
    pub link: String,
    pub action: Action,
    /// Why the app did not take a filled-in form.
    pub refused: Option<String>,
}

/// A link as a question to the person.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Shown {
    pub number: i64,
    /// This client was not shown it before.
    pub fresh: bool,
    pub answered: bool,
}

/// The name of question `number`. A new link gets a new name, because none may be used twice.
pub(super) fn name(number: i64) -> String {
    format!("open-{number}")
}

/// Show `link`, named by a digest, for what request `id` asks the person as `asked`.
pub(super) async fn show(from: &Caller, id: &str, asked: &str, link: &str) -> Result<Shown> {
    let line = &from.connection.line_id;
    show_in(&from.app.store.app_pool, line, id, (asked, link)).await
}

/// Show `form`, by its name, for what request `id` asks as `asked`. With `repeat` one that got no
/// answer is shown a second time; never a third.
pub(super) async fn show_form(
    from: &Caller,
    id: &str,
    (asked, form): (&str, &str),
    repeat: bool,
) -> Result<Shown> {
    let line = &from.connection.line_id;
    let unanswered_since = repeat.then(|| millis() - UNANSWERED);
    show_form_in(
        &from.app.store.app_pool,
        line,
        id,
        (asked, form),
        unanswered_since,
    )
    .await
}

async fn show_form_in(
    pool: &SqlitePool,
    line: &str,
    id: &str,
    (asked, form): (&str, &str),
    unanswered_since: Option<i64>,
) -> Result<Shown> {
    let again = format!("{form}{AGAIN}");
    let second: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM outside_task WHERE request_id=? AND line_id=? AND asked=? \
         AND (link=? OR (link=? AND answered IS NULL AND updated_at<=?)))",
    )
    .bind(id)
    .bind(line)
    .bind(asked)
    .bind(&again)
    .bind(form)
    .bind(unanswered_since)
    .fetch_one(pool)
    .await?;
    let name: &str = if second { &again } else { form };
    show_in(pool, line, id, (asked, name)).await
}

async fn show_in(
    pool: &SqlitePool,
    line: &str,
    id: &str,
    (asked, link): (&str, &str),
) -> Result<Shown> {
    let shown: Option<(i64, bool)> = sqlx::query_as(
        "SELECT links_shown,answered IS NOT NULL FROM outside_task \
         WHERE request_id=? AND line_id=? AND link=?",
    )
    .bind(id)
    .bind(line)
    .bind(link)
    .fetch_optional(pool)
    .await?;
    if let Some((number, answered)) = shown {
        return Ok(Shown {
            number,
            fresh: false,
            answered,
        });
    }
    clean(pool).await?;
    // Two requests at once show the same link under the same number.
    let (number, answered): (i64, bool) = sqlx::query_as(
        "INSERT INTO outside_task(request_id,line_id,links_shown,asked,link,updated_at) \
         VALUES(?,?,1,?,?,?) ON CONFLICT(request_id) DO UPDATE SET \
         links_shown=links_shown+(link IS NOT excluded.link),\
         answered=CASE WHEN link IS excluded.link THEN answered END,\
         asked=excluded.asked,link=excluded.link,updated_at=excluded.updated_at \
         RETURNING links_shown,answered IS NOT NULL",
    )
    .bind(id)
    .bind(line)
    .bind(asked)
    .bind(link)
    .bind(millis())
    .fetch_one(pool)
    .await?;
    Ok(Shown {
        number,
        fresh: true,
        answered,
    })
}

/// How the question for what request `id` asks as `asked` stands: `None` when none was shown, and
/// then what the client answered, if it did.
pub(super) async fn last(from: &Caller, id: &str, asked: &str) -> Result<Option<Option<Action>>> {
    let line = &from.connection.line_id;
    last_in(&from.app.store.app_pool, line, id, asked).await
}

async fn last_in(
    pool: &SqlitePool,
    line: &str,
    id: &str,
    asked: &str,
) -> Result<Option<Option<Action>>> {
    let answered: Option<Option<String>> = sqlx::query_scalar(
        "SELECT answered FROM outside_task WHERE request_id=? AND line_id=? AND asked=?",
    )
    .bind(id)
    .bind(line)
    .bind(asked)
    .fetch_optional(pool)
    .await?;
    Ok(answered.map(|answered| Action::of(&json!({"action":answered}))))
}

async fn clean(pool: &SqlitePool) -> Result<()> {
    sqlx::query(
        "DELETE FROM outside_task WHERE request_id IN \
         (SELECT request_id FROM outside_task WHERE updated_at<? LIMIT ?)",
    )
    .bind(millis() - KEPT)
    .bind(CLEANED)
    .execute(pool)
    .await?;
    Ok(())
}

/// Whether request `id` may still show `form` for what it asks as `asked`: not once it was
/// answered, nor after a link for the same.
pub(super) async fn may_ask(from: &Caller, id: &str, asked: &str, form: &str) -> Result<bool> {
    let line = &from.connection.line_id;
    may_ask_in(&from.app.store.app_pool, line, id, (asked, form)).await
}

async fn may_ask_in(
    pool: &SqlitePool,
    line: &str,
    id: &str,
    (asked, form): (&str, &str),
) -> Result<bool> {
    let over: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM outside_task WHERE request_id=? AND line_id=? AND asked=? \
         AND (link NOT IN (?,?) OR answered IS NOT NULL))",
    )
    .bind(id)
    .bind(line)
    .bind(asked)
    .bind(form)
    .bind(format!("{form}{AGAIN}"))
    .fetch_one(pool)
    .await?;
    Ok(!over)
}

/// What `responses` answers to the present question of request `id`, with what was filled in.
/// Answers to anything else are ignored.
pub(super) async fn read(
    from: &Caller,
    id: &str,
    responses: &Value,
) -> Result<Option<(Answered, Value)>> {
    let line = &from.connection.line_id;
    read_in(&from.app.store.app_pool, line, id, responses).await
}

async fn read_in(
    pool: &SqlitePool,
    line: &str,
    id: &str,
    responses: &Value,
) -> Result<Option<(Answered, Value)>> {
    let present: Option<(i64, String, String)> = sqlx::query_as(
        "SELECT links_shown,asked,link FROM outside_task \
         WHERE request_id=? AND line_id=? AND asked IS NOT NULL",
    )
    .bind(id)
    .bind(line)
    .fetch_optional(pool)
    .await?;
    let Some((number, asked, link)) = present else {
        return Ok(None);
    };
    let mut response = &responses[name(number)];
    let link = match link.strip_suffix(AGAIN) {
        // A late answer to the first showing is one to the same form.
        Some(form) => {
            if response.is_null() {
                response = &responses[name(number - 1)];
            }
            form.to_owned()
        }
        None => link,
    };
    Ok(Action::of(response).map(|action| {
        let answered = Answered {
            number,
            asked,
            link,
            action,
            refused: None,
        };
        (answered, response["content"].clone())
    }))
}

/// Keep `answered` for request `id`; the first answer stands.
pub(super) async fn keep(from: &Caller, id: &str, answered: &Answered) -> Result<()> {
    let line = &from.connection.line_id;
    keep_in(&from.app.store.app_pool, line, id, answered).await
}

async fn keep_in(pool: &SqlitePool, line: &str, id: &str, answered: &Answered) -> Result<()> {
    sqlx::query(
        "UPDATE outside_task SET answered=?,updated_at=? \
         WHERE request_id=? AND line_id=? AND links_shown=? AND answered IS NULL",
    )
    .bind(answered.action.as_str())
    .bind(millis())
    .bind(id)
    .bind(line)
    .bind(answered.number)
    .execute(pool)
    .await?;
    Ok(())
}

/// Task `id` ends with the link as text: the client cannot show it as a question.
pub(super) async fn end_as_text(from: &Caller, id: &str) -> Result<()> {
    let pool = &from.app.store.app_pool;
    clean(pool).await?;
    sqlx::query(
        "INSERT INTO outside_task(request_id,line_id,links_shown,ended_as_text,updated_at) \
         VALUES(?,?,0,1,?) ON CONFLICT(request_id) DO UPDATE SET \
         ended_as_text=1,updated_at=excluded.updated_at",
    )
    .bind(id)
    .bind(&from.connection.line_id)
    .bind(millis())
    .execute(pool)
    .await?;
    Ok(())
}

pub(super) async fn ended_as_text(from: &Caller, id: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM outside_task \
         WHERE request_id=? AND line_id=? AND ended_as_text=1)",
    )
    .bind(id)
    .bind(&from.connection.line_id)
    .fetch_one(&from.app.store.app_pool)
    .await?)
}

#[cfg(test)]
#[path = "links_tests.rs"]
mod tests;
