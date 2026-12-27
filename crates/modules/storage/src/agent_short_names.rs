//! The short name of each agent, the readable part of its links (`/a/<name>/mcp`,
//! `/app#/chat/<name>`), and whether people may find the agent by name when they connect an
//! outside agent. A name an agent once had is never given to another one, so an old link cannot
//! lead to somebody else.
use anyhow::{anyhow, Result};
use sha2::{Digest, Sha256};
use sqlx::{SqliteConnection, SqlitePool};

const SHORTEST: usize = 3;
const LONGEST: usize = 40;
/// Names one agent may ever hold: each is kept for good.
const MOST: i64 = 20;
/// What a stranger would take for this app, a part of it or a well-known assistant.
const RESERVED: [&str; 40] = [
    "a2a",
    "about",
    "account",
    "admin",
    "administrator",
    "anthropic",
    "api",
    "app",
    "auth",
    "billing",
    "chat",
    "chatgpt",
    "claude",
    "common",
    "copilot",
    "extensions",
    "gemini",
    "google",
    "health",
    "help",
    "login",
    "mail",
    "mcp",
    "mcp-tools",
    "microsoft",
    "null",
    "oauth",
    "official",
    "openai",
    "operator",
    "owner",
    "root",
    "security",
    "sign-in",
    "sign-up",
    "support",
    "system",
    "undefined",
    "webagent",
    "www",
];

/// Why an agent cannot have a name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refused {
    Form,
    Reserved,
    Taken,
    TooMany,
}

impl Refused {
    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::Form => {
                "Use 3 to 40 lower-case letters, digits and single hyphens, with at least one letter"
            }
            Self::Reserved => "This name is reserved. Choose another one.",
            Self::Taken => "Another agent has or had this name. Choose another one.",
            Self::TooMany => "This agent has had too many names. Go back to one of them.",
        }
    }
}

/// Create the tables; `agent_directory` must exist. The names stay when an agent is deleted.
pub(crate) async fn install(app: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS agent_short_names(name TEXT PRIMARY KEY,
            agent_id TEXT NOT NULL,current INTEGER NOT NULL,created_at INTEGER NOT NULL);
        CREATE UNIQUE INDEX IF NOT EXISTS agent_short_names_current
            ON agent_short_names(agent_id) WHERE current=1;
        CREATE TABLE IF NOT EXISTS agent_findable(agent_id TEXT PRIMARY KEY);
        CREATE TRIGGER IF NOT EXISTS agent_short_names_deleted AFTER DELETE ON agent_directory
        BEGIN
            UPDATE agent_short_names SET current=0 WHERE agent_id=OLD.id;
            DELETE FROM agent_findable WHERE agent_id=OLD.id;
        END;",
    )
    .execute(app)
    .await?;
    Ok(())
}

/// Whether an owner may choose `name`, apart from who has it.
pub fn allowed(name: &str) -> std::result::Result<(), Refused> {
    let form = (SHORTEST..=LONGEST).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && name.bytes().any(|byte| byte.is_ascii_lowercase())
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--");
    // `agent-` and 32 digits is the form of an agent's id, which chat links also take.
    let id = name
        .strip_prefix("agent-")
        .is_some_and(|rest| rest.len() == 32 && rest.bytes().all(|byte| byte.is_ascii_hexdigit()));
    if !form {
        Err(Refused::Form)
    } else if id || RESERVED.contains(&name) {
        Err(Refused::Reserved)
    } else {
        Ok(())
    }
}

/// The readable start of an automatic name.
fn slug(name: &str) -> String {
    let mut slug = String::new();
    for letter in name.chars().flat_map(char::to_lowercase) {
        if letter.is_ascii_alphanumeric() {
            slug.push(letter);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
        // Room for what makes it unique.
        if slug.len() == LONGEST - 10 {
            break;
        }
    }
    let slug = slug.trim_end_matches('-');
    if allowed(slug).is_ok() {
        slug.to_owned()
    } else if slug.is_empty() {
        "my-agent".to_owned()
    } else {
        format!("{slug}-agent")
    }
}

/// The short name of `agent` now.
pub async fn of_agent(app: &SqlitePool, agent: &str) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT name FROM agent_short_names WHERE agent_id=? AND current=1")
            .bind(agent)
            .fetch_optional(app)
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
    let base = slug(called);
    let digest = Sha256::digest(agent);
    let last = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]);
    let names = std::iter::once(base.clone())
        .chain((2..=9).map(|number| format!("{base}-{number}")))
        .chain(std::iter::once(format!("{base}-{last:08x}")));
    for name in names {
        // Another process may be naming the same agent, or taking the same name.
        sqlx::query(
            "INSERT OR IGNORE INTO agent_short_names(name,agent_id,current,created_at) \
             VALUES(?,?,1,unixepoch())",
        )
        .bind(&name)
        .bind(agent)
        .execute(app)
        .await?;
        if let Some(name) = of_agent(app, agent).await? {
            return Ok(name);
        }
    }
    Err(anyhow!("No short name is free for this agent"))
}

async fn refusal(
    conn: &mut SqliteConnection,
    agent: &str,
    name: &str,
) -> Result<std::result::Result<(), Refused>> {
    if let Err(refused) = allowed(name) {
        return Ok(Err(refused));
    }
    let holder: Option<String> =
        sqlx::query_scalar("SELECT agent_id FROM agent_short_names WHERE name=?")
            .bind(name)
            .fetch_optional(&mut *conn)
            .await?;
    if let Some(holder) = holder {
        return Ok(if holder == agent {
            Ok(())
        } else {
            Err(Refused::Taken)
        });
    }
    let held: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM agent_short_names WHERE agent_id=?")
        .bind(agent)
        .fetch_one(conn)
        .await?;
    Ok(if held < MOST {
        Ok(())
    } else {
        Err(Refused::TooMany)
    })
}

/// Whether `agent` could take `name` now.
pub async fn free(
    app: &SqlitePool,
    agent: &str,
    name: &str,
) -> Result<std::result::Result<(), Refused>> {
    refusal(&mut *app.acquire().await?, agent, name).await
}

/// Give `agent` the name `name`. From here on its old one leads nowhere.
pub async fn rename(
    app: &SqlitePool,
    agent: &str,
    name: &str,
) -> Result<std::result::Result<(), Refused>> {
    let mut tx = app.begin_with("BEGIN IMMEDIATE").await?;
    if let Err(refused) = refusal(&mut tx, agent, name).await? {
        return Ok(Err(refused));
    }
    sqlx::query("UPDATE agent_short_names SET current=0 WHERE agent_id=? AND current=1")
        .bind(agent)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO agent_short_names(name,agent_id,current,created_at) \
         VALUES(?,?,1,unixepoch()) ON CONFLICT(name) DO UPDATE SET current=1",
    )
    .bind(name)
    .bind(agent)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Ok(()))
}

/// Whether the owner lets people find `agent` by its name.
pub async fn findable(app: &SqlitePool, agent: &str) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM agent_findable WHERE agent_id=?)")
            .bind(agent)
            .fetch_one(app)
            .await?,
    )
}

pub async fn set_findable(app: &SqlitePool, agent: &str, on: bool) -> Result<()> {
    sqlx::query(if on {
        "INSERT OR IGNORE INTO agent_findable(agent_id) SELECT id FROM agent_directory WHERE id=?"
    } else {
        "DELETE FROM agent_findable WHERE agent_id=?"
    })
    .bind(agent)
    .execute(app)
    .await?;
    Ok(())
}

/// An agent whose name fits a search; whether the person may use it is still to be asked.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Match {
    pub agent_id: String,
    /// The person owns it.
    pub owned: bool,
    /// Its owner lets anyone find it by its name.
    pub findable: bool,
}

/// The agents whose name or short name contains `text`, the ones `person` owns first. Without
/// a person only findable ones. Who belongs to an agent is kept in that agent's own database,
/// so for a person every match is given and the caller asks each one.
pub async fn search(
    app: &SqlitePool,
    text: &str,
    person: Option<&str>,
    most: i64,
) -> Result<Vec<Match>> {
    let like: String = text.chars().fold("%".to_owned(), |mut like, letter| {
        if matches!(letter, '%' | '_' | '\\') {
            like.push('\\');
        }
        like.push(letter);
        like
    }) + "%";
    let rows: Vec<(String, bool, bool)> = sqlx::query_as(
        "SELECT agent_id,owned,findable FROM (SELECT d.id AS agent_id,n.name AS name,\
             s.name AS short,(?2 IS NOT NULL AND d.owner_id=?2) AS owned,\
             EXISTS(SELECT 1 FROM agent_findable f WHERE f.agent_id=d.id) AS findable \
             FROM agent_directory d JOIN agent_names n ON n.agent_id=d.id \
             LEFT JOIN agent_short_names s ON s.agent_id=d.id AND s.current=1) \
         WHERE (findable OR ?2 IS NOT NULL) \
             AND (name LIKE ?1 ESCAPE '\\' OR short LIKE ?1 ESCAPE '\\') \
         ORDER BY owned DESC,name COLLATE NOCASE,agent_id LIMIT ?3",
    )
    .bind(like)
    .bind(person)
    .bind(most)
    .fetch_all(app)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(agent_id, owned, findable)| Match {
            agent_id,
            owned,
            findable,
        })
        .collect())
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

    #[test]
    fn a_name_is_readable_and_never_looks_like_the_app_or_an_id() {
        for good in ["basil-ember", "abc", "a1-2b", &"a".repeat(40)] {
            assert_eq!(allowed(good), Ok(()), "{good}");
        }
        for bad in [
            "",
            "ab",
            "123",
            "-abc",
            "abc-",
            "a--b",
            "Basil",
            "a_b",
            "caf\u{e9}",
            "a b",
            &"a".repeat(41),
        ] {
            assert_eq!(allowed(bad), Err(Refused::Form), "{bad}");
        }
        for reserved in ["webagent", "claude", &format!("agent-{}", "0a".repeat(16))] {
            assert_eq!(allowed(reserved), Err(Refused::Reserved), "{reserved}");
        }
    }

    #[test]
    fn every_agent_name_makes_a_usable_start() {
        let long = "word ".repeat(30);
        for (name, expected) in [
            ("Basil & Ember", "basil-ember"),
            ("  Caf\u{e9} 7 ", "caf-7"),
            ("Claude", "claude-agent"),
            ("42", "42-agent"),
            ("\u{6771}\u{4eac}", "my-agent"),
        ] {
            assert_eq!(slug(name), expected);
        }
        let made = slug(&long);
        assert!(allowed(&format!("{made}-12345678")).is_ok(), "{made}");
    }

    #[tokio::test]
    async fn an_automatic_name_is_made_once_and_is_unique() {
        let app = app().await;
        assert_eq!(ensure(&app, "one", "Basil").await.unwrap(), "basil");
        assert_eq!(ensure(&app, "two", "Basil").await.unwrap(), "basil-2");
        // The display name may change; the link stays.
        assert_eq!(ensure(&app, "one", "Other").await.unwrap(), "basil");
        for number in 0..12 {
            ensure(&app, &format!("more-{number}"), "Basil").await.ok();
        }
        assert!(ensure(&app, "last", "Basil").await.unwrap().len() > "basil-9".len());
    }

    #[tokio::test]
    async fn an_old_name_leads_nowhere_and_is_never_given_away() {
        let app = app().await;
        ensure(&app, "one", "Basil").await.unwrap();
        assert_eq!(rename(&app, "one", "ember").await.unwrap(), Ok(()));
        assert_eq!(
            agent_of(&app, "ember").await.unwrap().as_deref(),
            Some("one")
        );
        assert_eq!(agent_of(&app, "basil").await.unwrap(), None);
        for name in ["basil", "ember"] {
            assert_eq!(free(&app, "two", name).await.unwrap(), Err(Refused::Taken));
            assert_eq!(
                rename(&app, "two", name).await.unwrap(),
                Err(Refused::Taken)
            );
        }
        // The agent itself may go back.
        assert_eq!(rename(&app, "one", "basil").await.unwrap(), Ok(()));
        assert_eq!(
            of_agent(&app, "one").await.unwrap().as_deref(),
            Some("basil")
        );
        for number in 0..MOST - 2 {
            let name = format!("name-{number}");
            assert_eq!(rename(&app, "one", &name).await.unwrap(), Ok(()));
        }
        let one_more = rename(&app, "one", "one-more").await.unwrap();
        assert_eq!(one_more, Err(Refused::TooMany));
        sqlx::query("DELETE FROM agent_directory WHERE id='one'")
            .execute(&app)
            .await
            .unwrap();
        assert_eq!(of_agent(&app, "one").await.unwrap(), None);
        assert_eq!(
            free(&app, "two", "basil").await.unwrap(),
            Err(Refused::Taken)
        );
    }

    #[tokio::test]
    async fn a_search_gives_strangers_only_what_an_owner_opened() {
        let app = app().await;
        let found = |text: &'static str, person: Option<&'static str>| {
            let app = app.clone();
            async move {
                let all = search(&app, text, person, 9).await.unwrap();
                all.into_iter().map(|one| one.agent_id).collect::<Vec<_>>()
            }
        };
        assert!(found("basil", None).await.is_empty());
        set_findable(&app, "two", true).await.unwrap();
        assert!(findable(&app, "two").await.unwrap());
        assert_eq!(found("BASIL", None).await, ["two"]);
        assert_eq!(found("100%", None).await, ["two"]);
        assert!(found("0_%", None).await.is_empty());
        // A person's own come first; the caller asks who belongs to the others.
        assert_eq!(found("", Some("ann")).await, ["one", "two", "three"]);
        let all = search(&app, "", Some("ann"), 9).await.unwrap();
        let marks: Vec<_> = all.iter().map(|one| (one.owned, one.findable)).collect();
        assert_eq!(marks, [(true, false), (false, true), (false, false)]);
        ensure(&app, "one", "Basil").await.unwrap();
        rename(&app, "one", "ember").await.unwrap();
        assert_eq!(found("ember", Some("ann")).await, ["one"]);
        set_findable(&app, "two", false).await.unwrap();
        assert!(found("basil", None).await.is_empty());
    }
}
