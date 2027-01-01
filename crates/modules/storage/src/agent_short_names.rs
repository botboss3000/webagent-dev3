//! The short name of each agent, the readable part of its links (`/agent/<name>/mcp`,
//! `/agent/<name>`): its display name and a random ending, so nobody can guess a link. Another
//! display name makes another short name. A name an agent once had is never given to another one,
//! so an old link cannot lead to somebody else.
use anyhow::{bail, Result};
use rand::Rng;
use sqlx::{SqliteConnection, SqlitePool};

/// Longest readable part, without the ending.
const READABLE: usize = 30;
/// Without vowels and look-alikes: an ending spells no word and can be read out.
const ENDING: &[u8] = b"bcdfghjkmnpqrstvwxz23456789";
/// Characters of an ending, and after [`SHORT_TRIES`] taken names in a row.
const SHORT: usize = 6;
const LONG: usize = 8;
const SHORT_TRIES: usize = 3;
const TRIES: usize = 20;

/// The app's own agent, which the general address leads to. It keeps the app's name.
pub const APP_AGENT: &str = "shared_default";
/// The app's name as a short name. No other agent can have it: theirs all end at random.
const APP_NAME: &str = "webagent";

/// Create the tables; `agent_directory` and `agent_names` must exist. The names stay when an agent
/// is deleted. An agent whose name was made without a random ending gets a new one, once.
pub(crate) async fn install(app: &SqlitePool) -> Result<()> {
    // One process at a time: the web part and the agent loop start together.
    let mut tx = app.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS agent_short_names(name TEXT PRIMARY KEY,
            agent_id TEXT NOT NULL,current INTEGER NOT NULL,created_at INTEGER NOT NULL);
        CREATE UNIQUE INDEX IF NOT EXISTS agent_short_names_current
            ON agent_short_names(agent_id) WHERE current=1;
        CREATE TRIGGER IF NOT EXISTS agent_short_names_deleted AFTER DELETE ON agent_directory
        BEGIN
            UPDATE agent_short_names SET current=0 WHERE agent_id=OLD.id;
        END;",
    )
    .execute(&mut *tx)
    .await?;
    let marked: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM pragma_table_info('agent_short_names') WHERE name='random'",
    )
    .fetch_one(&mut *tx)
    .await?;
    if marked == 0 {
        sqlx::raw_sql("ALTER TABLE agent_short_names ADD COLUMN random INTEGER NOT NULL DEFAULT 0")
            .execute(&mut *tx)
            .await?;
    }
    // The app's own agent keeps the name it has, also one its owner once typed.
    sqlx::query("UPDATE agent_short_names SET random=1 WHERE agent_id=? AND current=1")
        .bind(APP_AGENT)
        .execute(&mut *tx)
        .await?;
    let old: Vec<(String, String)> = sqlx::query_as(
        "SELECT s.agent_id,COALESCE(n.name,s.name) FROM agent_short_names s
         LEFT JOIN agent_names n ON n.agent_id=s.agent_id WHERE s.current=1 AND s.random=0",
    )
    .fetch_all(&mut *tx)
    .await?;
    for (agent, called) in old {
        give(&mut tx, &agent, &called, ending).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// The readable start of a name.
fn slug(name: &str) -> String {
    let mut slug = String::new();
    for letter in name.chars().flat_map(char::to_lowercase) {
        if letter.is_ascii_alphanumeric() {
            slug.push(letter);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
        if slug.len() == READABLE {
            break;
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "agent".to_owned()
    } else {
        slug.to_owned()
    }
}

fn ending(length: usize) -> String {
    let mut random = rand::thread_rng();
    (0..length)
        .map(|_| char::from(ENDING[random.gen_range(0..ENDING.len())]))
        .collect()
}

/// The short name of `agent` now.
pub async fn of_agent(app: &SqlitePool, agent: &str) -> Result<Option<String>> {
    now(&mut *app.acquire().await?, agent).await
}

async fn now(conn: &mut SqliteConnection, agent: &str) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT name FROM agent_short_names WHERE agent_id=? AND current=1")
            .bind(agent)
            .fetch_optional(conn)
            .await?,
    )
}

/// The agent that has `name` now.
pub async fn agent_of(app: &SqlitePool, name: &str) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT agent_id FROM agent_short_names WHERE name=? AND current=1")
            .bind(name)
            .fetch_optional(app)
            .await?,
    )
}

/// The short name of the registered `agent`, made from its display name `called` when it has
/// none yet.
pub async fn ensure(app: &SqlitePool, agent: &str, called: &str) -> Result<String> {
    if let Some(name) = of_agent(app, agent).await? {
        return Ok(name);
    }
    let mut tx = app.begin_with("BEGIN IMMEDIATE").await?;
    // Another process may have named it meanwhile.
    let name = match now(&mut tx, agent).await? {
        Some(name) => name,
        None => give(&mut tx, agent, called, ending).await?,
    };
    tx.commit().await?;
    Ok(name)
}

/// A new short name for `agent`, whose display name is now `called`. From here on its old one leads
/// nowhere. The app's own agent keeps its name.
pub async fn rename(app: &SqlitePool, agent: &str, called: &str) -> Result<String> {
    if agent == APP_AGENT {
        return ensure(app, agent, called).await;
    }
    let mut tx = app.begin_with("BEGIN IMMEDIATE").await?;
    let name = give(&mut tx, agent, called, ending).await?;
    tx.commit().await?;
    Ok(name)
}

/// Retire the name of `agent` and give it a new one. Storing the name is what proves it is free;
/// a taken one is tried again with another ending from `ending`.
async fn give(
    conn: &mut SqliteConnection,
    agent: &str,
    called: &str,
    mut ending: impl FnMut(usize) -> String,
) -> Result<String> {
    sqlx::query("UPDATE agent_short_names SET current=0 WHERE agent_id=? AND current=1")
        .bind(agent)
        .execute(&mut *conn)
        .await?;
    if agent == APP_AGENT {
        let kept = sqlx::query(
            "INSERT INTO agent_short_names(name,agent_id,current,created_at,random) \
             VALUES(?,?,1,unixepoch(),1) ON CONFLICT(name) DO UPDATE SET current=1,random=1 \
             WHERE agent_id=excluded.agent_id",
        )
        .bind(APP_NAME)
        .bind(agent)
        .execute(&mut *conn)
        .await?;
        if kept.rows_affected() == 1 {
            return Ok(APP_NAME.to_owned());
        }
    }
    let readable = slug(called);
    for attempt in 0..TRIES {
        let length = if attempt < SHORT_TRIES { SHORT } else { LONG };
        let name = format!("{readable}-{}", ending(length));
        let stored = sqlx::query(
            "INSERT INTO agent_short_names(name,agent_id,current,created_at,random) \
             VALUES(?,?,1,unixepoch(),1) ON CONFLICT(name) DO NOTHING",
        )
        .bind(&name)
        .bind(agent)
        .execute(&mut *conn)
        .await?;
        if stored.rows_affected() == 1 {
            return Ok(name);
        }
    }
    bail!("No short name is free for this agent")
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn app() -> SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::raw_sql(
            "CREATE TABLE agent_directory(id TEXT PRIMARY KEY,owner_id TEXT NOT NULL);
            CREATE TABLE agent_names(agent_id TEXT PRIMARY KEY,name TEXT NOT NULL);
            INSERT INTO agent_directory VALUES('one','ann'),('two','ben'),('three','ben');
            INSERT INTO agent_names VALUES('one','Basil & Ember'),('two','Basil 100%'),
                ('three','Bikes');",
        )
        .execute(&pool)
        .await
        .unwrap();
        install(&pool).await.unwrap();
        install(&pool).await.unwrap();
        pool
    }

    /// `readable`-`length` characters of an ending.
    fn made(name: &str, readable: &str, length: usize) -> bool {
        name.strip_prefix(readable)
            .and_then(|rest| rest.strip_prefix('-'))
            .is_some_and(|rest| {
                rest.len() == length && rest.bytes().all(|byte| ENDING.contains(&byte))
            })
    }

    #[test]
    fn every_agent_name_makes_a_usable_start() {
        for (name, expected) in [
            ("Basil & Ember", "basil-ember"),
            ("  Caf\u{e9} 7 ", "caf-7"),
            ("Claude", "claude"),
            ("42", "42"),
            ("\u{6771}\u{4eac}", "agent"),
        ] {
            assert_eq!(slug(name), expected);
        }
        assert!(slug(&"word ".repeat(30)).len() <= READABLE);
    }

    #[tokio::test]
    async fn every_name_ends_at_random_and_another_display_name_makes_a_new_one() {
        let app = app().await;
        let one = ensure(&app, "one", "Basil").await.unwrap();
        let two = ensure(&app, "two", "Basil").await.unwrap();
        assert!(made(&one, "basil", SHORT), "{one}");
        assert!(made(&two, "basil", SHORT), "{two}");
        assert_ne!(one, two);
        assert_eq!(ensure(&app, "one", "Other").await.unwrap(), one);

        let next = rename(&app, "one", "Ember").await.unwrap();
        assert!(made(&next, "ember", SHORT), "{next}");
        assert_eq!(agent_of(&app, &next).await.unwrap().as_deref(), Some("one"));
        assert_eq!(agent_of(&app, &one).await.unwrap(), None);
        // There is no limit, and going back to a display name makes another ending.
        for _ in 0..30 {
            assert_ne!(rename(&app, "one", "Basil").await.unwrap(), one);
        }
        sqlx::query("DELETE FROM agent_directory WHERE id='one'")
            .execute(&app)
            .await
            .unwrap();
        assert_eq!(of_agent(&app, "one").await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_taken_name_is_tried_again_and_longer_after_three() {
        let app = app().await;
        let mut conn = app.acquire().await.unwrap();
        let same = |length: usize| "b".repeat(length);
        let first = give(&mut conn, "one", "Basil", same).await.unwrap();
        assert_eq!(first, "basil-bbbbbb");
        // Retired, and still nobody else's.
        give(&mut conn, "one", "Ember", same).await.unwrap();
        let mut asked = Vec::new();
        let second = give(&mut conn, "two", "Basil", |length| {
            asked.push(length);
            same(length)
        })
        .await
        .unwrap();
        assert_eq!(second, "basil-bbbbbbbb");
        assert_eq!(asked, [SHORT, SHORT, SHORT, LONG]);
        assert!(give(&mut conn, "three", "Basil", same).await.is_err());
    }

    #[tokio::test]
    async fn the_apps_own_agent_keeps_the_apps_name() {
        let app = app().await;
        for called in ["Basil", "Ember"] {
            let name = rename(&app, APP_AGENT, called).await.unwrap();
            assert_eq!(name, APP_NAME);
        }
        let other = ensure(&app, "one", "WebAgent").await.unwrap();
        assert!(made(&other, "webagent", SHORT), "{other}");
    }

    #[tokio::test]
    async fn names_from_before_get_a_random_ending_once() {
        let app = app().await;
        sqlx::raw_sql(
            "ALTER TABLE agent_short_names DROP COLUMN random;
            INSERT INTO agent_short_names VALUES('typed','shared_default',1,1),
                ('basil-ember','one',1,1),('older','one',0,1),('chosen','unnamed',1,1);",
        )
        .execute(&app)
        .await
        .unwrap();
        install(&app).await.unwrap();
        let of = |agent: &'static str| {
            let app = app.clone();
            async move { of_agent(&app, agent).await.unwrap().unwrap() }
        };
        let (one, unnamed) = (of("one").await, of("unnamed").await);
        assert!(made(&one, "basil-ember", SHORT), "{one}");
        assert!(made(&unnamed, "chosen", SHORT), "{unnamed}");
        assert_eq!(of(APP_AGENT).await, "typed");
        assert_eq!(agent_of(&app, "basil-ember").await.unwrap(), None);
        install(&app).await.unwrap();
        assert_eq!((of("one").await, of("unnamed").await), (one, unnamed));
    }
}
