//! The links outside agents hand to their person and the pages opened by them: making one,
//! looking at one, using it once, and the check every request of an open page repeats.
use crate::standing::still_open;
use crate::store::{connection, digest};
use anyhow::{anyhow, Result};
use rand::RngCore;
use serde_json::json;
use sqlx::{sqlite::SqliteRow, Row, SqliteConnection, SqlitePool};
use webagent_access::{Principal, Role};
use webagent_accounts_host::AccountsStore;
use webagent_outside_agents::{
    hex, is_link_token, is_page_credential, link_token, Connection, LinkFacts, LinkRefusal,
    Standing, Who, LINKS_PER_REQUEST, LINK_SECONDS, PAGE_PREFIX, PAGE_SECONDS, REOPEN_AFTER,
};
use webagent_person_requests::requests::{look_up, State, Stored};
use webagent_storage_host::StorageStore;

/// The sealed key the links are made from, one per installation.
const KEY: &str = "handover_link_key";
/// How long a link or page stays after its time, so a late visitor reads why it is over.
const RETENTION: i64 = 7 * 24 * 60 * 60;

/// Create the two tables in the application database. They are there, and not in the person's
/// own, because nobody knows whose link it is before it is looked up.
pub(crate) async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS handover_links(
            token_hash BLOB PRIMARY KEY,link_id TEXT NOT NULL UNIQUE,who TEXT NOT NULL,
            user_id TEXT NOT NULL,session_id TEXT NOT NULL,agent_id TEXT NOT NULL,
            request_id TEXT NOT NULL,connection_id TEXT NOT NULL,created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,used_at INTEGER,ended_at INTEGER);
        CREATE INDEX IF NOT EXISTS handover_links_request ON handover_links(request_id,created_at);
        CREATE INDEX IF NOT EXISTS handover_links_connection ON handover_links(connection_id);
        CREATE INDEX IF NOT EXISTS handover_links_end ON handover_links(expires_at);
        CREATE TABLE IF NOT EXISTS handover_pages(
            token_hash BLOB PRIMARY KEY,user_id TEXT NOT NULL,generation TEXT NOT NULL,
            session_id TEXT NOT NULL,agent_id TEXT NOT NULL,connection_id TEXT NOT NULL,
            created_at INTEGER NOT NULL,expires_at INTEGER NOT NULL,ended_at INTEGER);
        CREATE INDEX IF NOT EXISTS handover_pages_chat ON handover_pages(session_id);
        CREATE INDEX IF NOT EXISTS handover_pages_connection ON handover_pages(connection_id);
        CREATE INDEX IF NOT EXISTS handover_pages_end ON handover_pages(expires_at);",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// When a caller that already had a link gets another one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Renew {
    /// Only when the last one ran out unopened.
    Expired,
    /// Also when it was opened a while ago and the request still waits: its page may be lost.
    Lost,
    /// The caller asks for a new one; the earlier ones end.
    Asked,
}

/// What a caller may hand to its person.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Handed {
    /// The part of the address after `/handover#`, and when it stops working.
    Link { token: String, expires_at: i64 },
    /// The person opened the last link at this time and has not answered yet.
    Opened { at: i64 },
    /// The request does not wait any more, or its connection is over.
    Settled,
    /// The request has had all the links it may have.
    Full,
}

/// The link for waiting request `request_id` of `user`, the one still unused if there is one.
pub async fn link_for(
    store: &StorageStore,
    user: &str,
    request_id: &str,
    renew: Renew,
    now: i64,
) -> Result<Handed> {
    let owner = store.for_user(user).await?;
    let Some(request) = look_up(&owner, request_id).await? else {
        return Ok(Handed::Settled);
    };
    if request.state != State::Waiting {
        return Ok(Handed::Settled);
    }
    let Standing::Open(connection) = still_open(store, &request.connection_id, now).await? else {
        return Ok(Handed::Settled);
    };
    if connection.user_id != user {
        return Err(anyhow!("A request names another person's connection"));
    }
    let who = if is_guest(store, user).await? {
        Who::Visitor
    } else {
        Who::Account
    };
    let mut tx = store.app_pool.begin_with("BEGIN IMMEDIATE").await?;
    let key = link_key(store, &mut tx).await?;
    let made: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM handover_links WHERE request_id=?")
        .bind(request_id)
        .fetch_one(&mut *tx)
        .await?;
    let last = sqlx::query(
        "SELECT * FROM handover_links WHERE request_id=? ORDER BY created_at DESC,rowid DESC LIMIT 1",
    )
    .bind(request_id)
    .fetch_optional(&mut *tx)
    .await?
    .map(|row| Link::of(&row))
    .transpose()?;
    if let Some(last) = last.filter(|_| renew != Renew::Asked) {
        match last.used_at {
            Some(at) if renew == Renew::Expired || now < at + REOPEN_AFTER => {
                return Ok(Handed::Opened { at });
            }
            None if last.ended_at.is_none() && now < last.expires_at => {
                return Ok(Handed::Link {
                    token: link_token(&key, &last.facts()),
                    expires_at: last.expires_at,
                });
            }
            _ => {}
        }
    }
    if made >= LINKS_PER_REQUEST {
        return Ok(Handed::Full);
    }
    let link = Link {
        link_id: uuid::Uuid::new_v4().to_string(),
        who,
        user_id: user.to_owned(),
        session_id: request.session_id,
        agent_id: connection.agent_id.clone(),
        request_id: request_id.to_owned(),
        connection_id: request.connection_id,
        expires_at: now + LINK_SECONDS,
        used_at: None,
        ended_at: None,
    };
    let token = link_token(&key, &link.facts());
    sqlx::query("UPDATE handover_links SET ended_at=? WHERE request_id=? AND used_at IS NULL AND ended_at IS NULL")
        .bind(now)
        .bind(request_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO handover_links(token_hash,link_id,who,user_id,session_id,agent_id,\
         request_id,connection_id,created_at,expires_at) VALUES(?,?,?,?,?,?,?,?,?,?)",
    )
    .bind(digest(&token))
    .bind(&link.link_id)
    .bind(link.who.as_str())
    .bind(&link.user_id)
    .bind(&link.session_id)
    .bind(&link.agent_id)
    .bind(&link.request_id)
    .bind(&link.connection_id)
    .bind(now)
    .bind(link.expires_at)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Handed::Link {
        token,
        expires_at: link.expires_at,
    })
}

/// The installation's link key, made at its first use.
async fn link_key(store: &StorageStore, conn: &mut SqliteConnection) -> Result<[u8; 32]> {
    let mut random = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut random);
    sqlx::query("INSERT OR IGNORE INTO docs(key,value) VALUES(?,?)")
        .bind(KEY)
        .bind(store.seal(&json!(random))?)
        .execute(&mut *conn)
        .await?;
    let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
        .bind(KEY)
        .fetch_one(conn)
        .await?;
    Ok(serde_json::from_value(store.unseal(&raw)?)?)
}

/// One stored link; its token is stored only as a digest.
pub(crate) struct Link {
    link_id: String,
    pub who: Who,
    pub user_id: String,
    pub session_id: String,
    pub agent_id: String,
    pub request_id: String,
    connection_id: String,
    pub expires_at: i64,
    used_at: Option<i64>,
    ended_at: Option<i64>,
}

impl Link {
    fn of(row: &SqliteRow) -> Result<Self> {
        Ok(Self {
            link_id: row.get("link_id"),
            who: Who::parse(row.get("who")).ok_or_else(|| anyhow!("Unknown kind of link"))?,
            user_id: row.get("user_id"),
            session_id: row.get("session_id"),
            agent_id: row.get("agent_id"),
            request_id: row.get("request_id"),
            connection_id: row.get("connection_id"),
            expires_at: row.get("expires_at"),
            used_at: row.get("used_at"),
            ended_at: row.get("ended_at"),
        })
    }

    fn facts(&self) -> LinkFacts<'_> {
        LinkFacts {
            link_id: &self.link_id,
            user_id: &self.user_id,
            session_id: &self.session_id,
            request_id: &self.request_id,
            expires_at: self.expires_at,
        }
    }
}

/// A link that opens something now, and what it is about.
pub(crate) struct Usable {
    pub link: Link,
    pub connection: Connection,
    pub request: Stored,
}

/// What `token` opens now. Looking never uses a link up, so a mail scanner or a link preview
/// does no harm.
pub(crate) async fn look(
    store: &StorageStore,
    token: &str,
    now: i64,
) -> Result<Result<Usable, LinkRefusal>> {
    if !is_link_token(token) {
        return Ok(Err(LinkRefusal::Unknown));
    }
    let Some(row) = sqlx::query("SELECT * FROM handover_links WHERE token_hash=?")
        .bind(digest(token))
        .fetch_optional(&store.app_pool)
        .await?
    else {
        return Ok(Err(LinkRefusal::Unknown));
    };
    let link = Link::of(&row)?;
    if link.ended_at.is_some() {
        // Ended with its connection, or because the caller made a newer one.
        let gone = connection(store, &link.connection_id)
            .await?
            .is_none_or(|connection| connection.over(now).is_some());
        return Ok(Err(if gone {
            LinkRefusal::ConnectionEnded
        } else {
            LinkRefusal::Expired
        }));
    }
    if link.expires_at <= now {
        return Ok(Err(LinkRefusal::Expired));
    }
    if link.used_at.is_some() {
        return Ok(Err(LinkRefusal::Used(link.who)));
    }
    let Standing::Open(connection) = still_open(store, &link.connection_id, now).await? else {
        return Ok(Err(LinkRefusal::ConnectionEnded));
    };
    let owner = store.for_user(&link.user_id).await?;
    let request = look_up(&owner, &link.request_id).await?;
    let Some(request) = request.filter(|request| request.session_id == link.session_id) else {
        return Ok(Err(LinkRefusal::Settled { answered: false }));
    };
    if request.state != State::Waiting {
        let answered = request.state.answered();
        return Ok(Err(LinkRefusal::Settled { answered }));
    }
    Ok(Ok(Usable {
        link,
        connection: *connection,
        request,
    }))
}

/// Use the link of a person with an account: it names the chat and gives no access at all.
pub(crate) async fn open(
    store: &StorageStore,
    token: &str,
    now: i64,
) -> Result<Result<Link, LinkRefusal>> {
    let usable = match look(store, token, now).await? {
        Ok(usable) if usable.link.who == Who::Account => usable,
        Ok(_) => return Ok(Err(LinkRefusal::Unknown)),
        Err(refusal) => return Ok(Err(refusal)),
    };
    let mut tx = store.app_pool.begin_with("BEGIN IMMEDIATE").await?;
    if !spend(&mut tx, token, now).await? {
        return Ok(Err(LinkRefusal::Used(Who::Account)));
    }
    tx.commit().await?;
    Ok(Ok(usable.link))
}

/// A visitor's opened page.
pub(crate) struct Opened {
    /// Shown once, to the page; only its digest is stored.
    pub credential: String,
    pub expires_at: i64,
    pub link: Link,
}

/// Use a visitor's link: the page that sent it, and no other, gets a credential for this one
/// chat. An earlier page of the chat ends.
pub(crate) async fn visit(
    store: &StorageStore,
    token: &str,
    now: i64,
) -> Result<Result<Opened, LinkRefusal>> {
    let usable = match look(store, token, now).await? {
        Ok(usable) if usable.link.who == Who::Visitor => usable,
        Ok(_) => return Ok(Err(LinkRefusal::Unknown)),
        Err(refusal) => return Ok(Err(refusal)),
    };
    // A guest who has made an account since then signs in like everyone with one.
    if !is_guest(store, &usable.link.user_id).await? {
        return Ok(Err(LinkRefusal::ConnectionEnded));
    }
    let mut random = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut random);
    let credential = format!("{PAGE_PREFIX}{}", hex(&random));
    let expires_at = now + PAGE_SECONDS;
    let mut tx = store.app_pool.begin_with("BEGIN IMMEDIATE").await?;
    if !spend(&mut tx, token, now).await? {
        return Ok(Err(LinkRefusal::Used(Who::Visitor)));
    }
    sqlx::query("UPDATE handover_pages SET ended_at=? WHERE session_id=? AND ended_at IS NULL")
        .bind(now)
        .bind(&usable.link.session_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO handover_pages(token_hash,user_id,generation,session_id,agent_id,\
         connection_id,created_at,expires_at) VALUES(?,?,?,?,?,?,?,?)",
    )
    .bind(digest(&credential))
    .bind(&usable.link.user_id)
    .bind(&usable.connection.basis.generation)
    .bind(&usable.link.session_id)
    .bind(&usable.link.agent_id)
    .bind(&usable.link.connection_id)
    .bind(now)
    .bind(expires_at)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Ok(Opened {
        credential,
        expires_at,
        link: usable.link,
    }))
}

/// Mark the link used in one statement, so of several tries at once exactly one succeeds.
async fn spend(conn: &mut SqliteConnection, token: &str, now: i64) -> Result<bool> {
    let used = sqlx::query(
        "UPDATE handover_links SET used_at=?1 \
         WHERE token_hash=?2 AND used_at IS NULL AND ended_at IS NULL AND expires_at>?1",
    )
    .bind(now)
    .bind(digest(token))
    .execute(conn)
    .await?;
    Ok(used.rows_affected() == 1)
}

async fn is_guest(store: &StorageStore, user: &str) -> Result<bool> {
    let account = store.account_by_id(user).await?;
    Ok(account
        .map(|account| Principal::from_account(&account))
        .transpose()?
        .is_some_and(|principal| principal.role == Role::Guest))
}

/// What an open page's credential stands for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Page {
    /// Names the credential inside the app; not the credential itself.
    pub key: String,
    pub user_id: String,
    pub session_id: String,
    pub agent_id: String,
    pub generation: String,
    pub expires_at: i64,
}

/// The start of [`Page::key`].
pub const PAGE_KEY: &str = "handover_page:";

/// The page of `credential`, checked in full: its time, the visitor, the chat, the connection
/// and the agent's present rules. `None` when any of them has ended.
pub(crate) async fn page(store: &StorageStore, credential: &str, now: i64) -> Result<Option<Page>> {
    if !is_page_credential(credential) {
        return Ok(None);
    }
    let key = format!("{PAGE_KEY}{}", hex(&digest(credential)));
    live_page(store, &key, now).await
}

/// The same check by [`Page::key`], which an open event stream repeats.
pub async fn live_page(store: &StorageStore, key: &str, now: i64) -> Result<Option<Page>> {
    let row = sqlx::query(
        "SELECT * FROM handover_pages WHERE token_hash=unhex(?) AND ended_at IS NULL \
         AND expires_at>?",
    )
    .bind(key.strip_prefix(PAGE_KEY).unwrap_or_default())
    .bind(now)
    .fetch_optional(&store.app_pool)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let page = Page {
        key: key.to_owned(),
        user_id: row.get("user_id"),
        session_id: row.get("session_id"),
        agent_id: row.get("agent_id"),
        generation: row.get("generation"),
        expires_at: row.get("expires_at"),
    };
    // The account, its sign-in generation, the agent and the level's switch.
    let standing = still_open(store, &row.get::<String, _>("connection_id"), now).await?;
    let Standing::Open(connection) = standing else {
        return Ok(None);
    };
    if connection.user_id != page.user_id
        || connection.basis.generation != page.generation
        || !is_guest(store, &page.user_id).await?
    {
        return Ok(None);
    }
    let owner = store.for_user(&page.user_id).await?;
    let chat = owner.get(&format!("session:{}", page.session_id)).await?;
    Ok(chat
        .is_some_and(|chat| chat["status"] == "active")
        .then_some(page))
}

/// End every link and page of a connection, in the transaction that ends it.
pub(crate) async fn end_for_connection(
    conn: &mut SqliteConnection,
    id: &str,
    now: i64,
) -> Result<()> {
    for table in ["handover_links", "handover_pages"] {
        let end =
            format!("UPDATE {table} SET ended_at=? WHERE connection_id=? AND ended_at IS NULL");
        sqlx::query(&end)
            .bind(now)
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// Delete old rows, at most `rows` of each table.
pub(crate) async fn pass(store: &StorageStore, now: i64, rows: i64) -> Result<()> {
    for table in ["handover_links", "handover_pages"] {
        let old = format!(
            "DELETE FROM {table} WHERE rowid IN \
             (SELECT rowid FROM {table} WHERE expires_at<=? LIMIT ?)"
        );
        sqlx::query(&old)
            .bind(now - RETENTION)
            .bind(rows)
            .execute(&store.app_pool)
            .await?;
    }
    Ok(())
}
