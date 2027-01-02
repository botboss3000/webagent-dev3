//! Codes and tokens: 32 random bytes as hex behind a prefix, stored only as digests.
use crate::standing::{address_leads, rights, standing, Rights};
use crate::store::{audit, connection_of, digest, end_in, Sealed, COLUMNS};
use anyhow::Result;
use rand::RngCore;
use serde_json::json;
use sqlx::{Row, SqliteConnection};
use std::fmt::Write as _;
use webagent_access::outside_access::Settings;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_outside_agents::{
    client_key, pkce_matches, same_resource, Approved, Basis, ClientFacts, EndReason, Pause,
    Standing, Way,
};
use webagent_storage_host::StorageStore;

const CODE: &str = "code";
const ACCESS: &str = "access";
const REFRESH: &str = "refresh";
/// Only how a fixed token begins; it is stored as an access token.
const FIXED: &str = "fixed";

/// A code is collected at once by the app the browser returns to.
const CODE_SECONDS: i64 = 60;
const ACCESS_SECONDS: i64 = 60 * 60;
/// A connection's whole life; renewing a token never extends it.
pub(crate) const CONNECTION_SECONDS: i64 = 30 * 24 * 60 * 60;
/// An app that lost the answer may renew with the same token again this long.
const RETRY_SECONDS: i64 = 60;

/// A new pair for the app; neither text is stored.
#[derive(Eq, PartialEq)]
pub struct Tokens {
    pub access: String,
    pub refresh: String,
    /// Seconds the access token works.
    pub expires_in: i64,
}

/// Why no tokens are given. Storage faults are errors instead: an app told that its grant is
/// invalid throws its connection away.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    /// The code or renewal token is unknown, used, over, or not this app's.
    InvalidGrant,
    /// It was given for another agent or way.
    InvalidTarget,
    /// The person already has this many open connections.
    TooMany(u32),
    /// The app-wide switch is off; the connection stays and works again later.
    Unavailable,
}

/// What the app sends to collect its first tokens.
pub struct Exchange<'a> {
    pub code: &'a str,
    pub client_id: &'a str,
    pub redirect_uri: &'a str,
    pub verifier: &'a str,
    pub resource: &'a str,
}

/// What the app sends to renew its tokens.
pub struct Refresh<'a> {
    pub token: &'a str,
    pub client_id: &'a str,
    pub resource: Option<&'a str>,
}

fn new_token(kind: &str) -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let prefix = match kind {
        CODE => "wac_",
        ACCESS => "waa_",
        FIXED => "wat_",
        _ => "war_",
    };
    bytes.iter().fold(prefix.to_owned(), |mut token, byte| {
        let _ = write!(token, "{byte:02x}");
        token
    })
}

/// The one-time code for a request the person just allowed. Nothing is connected until the app
/// collects it.
pub async fn issue_code(store: &StorageStore, approved: &Approved, now: i64) -> Result<String> {
    let code = new_token(CODE);
    sqlx::query(
        "INSERT INTO outside_tokens(token_hash,kind,user_id,created_at,expires_at,value) \
         VALUES(?,?,?,?,?,?)",
    )
    .bind(digest(&code))
    .bind(CODE)
    .bind(&approved.user_id)
    .bind(now)
    .bind(now + CODE_SECONDS)
    .bind(store.seal(&serde_json::to_value(approved)?)?)
    .execute(&store.app_pool)
    .await?;
    Ok(code)
}

/// Collect the tokens of an allowed request: makes the connection. A second use of the code
/// means that two parties hold it, so it ends the connection the first use made.
pub async fn exchange(
    store: &StorageStore,
    sent: &Exchange<'_>,
    now: i64,
) -> Result<std::result::Result<Tokens, Refusal>> {
    let hash = digest(sent.code);
    let row = sqlx::query(
        "SELECT value,used_at,expires_at FROM outside_tokens WHERE token_hash=? AND kind=?",
    )
    .bind(&hash)
    .bind(CODE)
    .fetch_optional(&store.app_pool)
    .await?;
    let Some(row) = row else {
        return Ok(Err(Refusal::InvalidGrant));
    };
    if row.get::<Option<i64>, _>("used_at").is_some() {
        end_of_code(store, &hash, now).await?;
        return Ok(Err(Refusal::InvalidGrant));
    }
    let approved: Approved =
        serde_json::from_value(store.unseal(&row.get::<Vec<u8>, _>("value"))?)?;
    if row.get::<i64, _>("expires_at") <= now
        || approved.client.client_id != sent.client_id
        || approved.redirect_uri != sent.redirect_uri
        || !pkce_matches(sent.verifier, &approved.code_challenge)
    {
        return Ok(Err(Refusal::InvalidGrant));
    }
    if !same_resource(sent.resource, &approved.resource) {
        return Ok(Err(Refusal::InvalidTarget));
    }
    let (user, agent, way) = (&approved.user_id, &approved.agent_id, approved.way);
    if !address_leads(store, &approved.resource, agent).await? {
        return Ok(Err(Refusal::InvalidGrant));
    }
    match rights(store, user, agent, way, &approved.basis).await? {
        Rights::Open => {}
        Rights::Paused(Pause::AppOff) => return Ok(Err(Refusal::Unavailable)),
        Rights::Paused(_) | Rights::Lost(_) => return Ok(Err(Refusal::InvalidGrant)),
    }
    let most = Settings::live(&store.read_access_policy()?).connections_per_person;
    let key = client_key(&approved.client, &approved.redirect_uri);

    let mut tx = store.app_pool.begin_with("BEGIN IMMEDIATE").await?;
    let full = open_of(&mut tx, user, now).await? >= i64::from(most);
    let id = uuid::Uuid::new_v4().to_string();
    let spent = sqlx::query(
        "UPDATE outside_tokens SET used_at=?,connection_id=? WHERE token_hash=? AND used_at IS NULL",
    )
    .bind(now)
    .bind(&id)
    .bind(&hash)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if spent == 0 {
        // Another use of the same code won since the read above.
        drop(tx);
        end_of_code(store, &hash, now).await?;
        return Ok(Err(Refusal::InvalidGrant));
    }
    if full {
        // The dropped transaction leaves the code unused.
        return Ok(Err(Refusal::TooMany(most)));
    }
    let expires_at = now + CONNECTION_SECONDS;
    let made = New {
        id: &id,
        user,
        agent,
        way,
        expires_at,
        unused_after: None,
        client_key: key,
        visitor_proof: approved.visitor_proof.as_deref(),
        resource: &approved.resource,
        client: &approved.client,
        basis: &approved.basis,
    };
    open_in(store, &mut tx, made, now).await?;
    let tokens = new_pair(&mut tx, &id, user, None, expires_at, now).await?;
    tx.commit().await?;
    if approved.visitor_proof.is_none() {
        announce(store, user, now).await;
    }
    Ok(Ok(tokens))
}

/// The open connections of `user`.
pub(crate) async fn open_of(conn: &mut SqliteConnection, user: &str, now: i64) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COUNT(*) FROM outside_connections \
         WHERE user_id=? AND ended_at IS NULL AND expires_at>?",
    )
    .bind(user)
    .bind(now)
    .fetch_one(conn)
    .await?)
}

/// A connection to be written down.
pub(crate) struct New<'a> {
    pub id: &'a str,
    pub user: &'a str,
    pub agent: &'a str,
    pub way: Way,
    pub expires_at: i64,
    pub unused_after: Option<i64>,
    pub client_key: Vec<u8>,
    pub visitor_proof: Option<&'a [u8]>,
    pub resource: &'a str,
    pub client: &'a ClientFacts,
    pub basis: &'a Basis,
}

/// Write `new` down, on the line of the person's last connection with the same app, agent and way.
pub(crate) async fn open_in(
    store: &StorageStore,
    conn: &mut SqliteConnection,
    new: New<'_>,
    now: i64,
) -> Result<()> {
    let line: Option<String> = sqlx::query_scalar(
        "SELECT line_id FROM outside_connections \
         WHERE user_id=? AND agent_id=? AND way=? AND client_key=? \
         ORDER BY created_at DESC,rowid DESC LIMIT 1",
    )
    .bind(new.user)
    .bind(new.agent)
    .bind(new.way.as_str())
    .bind(&new.client_key)
    .fetch_optional(&mut *conn)
    .await?;
    let sealed = Sealed {
        resource: new.resource.to_owned(),
        client: new.client.clone(),
        basis: new.basis.clone(),
    };
    sqlx::query(
        "INSERT INTO outside_connections(id,line_id,user_id,agent_id,way,created_at,expires_at,\
         unused_after,client_key,visitor_proof,value) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
    )
    .bind(new.id)
    .bind(line.unwrap_or_else(|| uuid::Uuid::new_v4().to_string()))
    .bind(new.user)
    .bind(new.agent)
    .bind(new.way.as_str())
    .bind(now)
    .bind(new.expires_at)
    .bind(new.unused_after)
    .bind(new.client_key)
    .bind(new.visitor_proof)
    .bind(store.seal(&serde_json::to_value(sealed)?)?)
    .execute(&mut *conn)
    .await?;
    let detail = json!({"connection_id":new.id,"user_id":new.user,"agent_id":new.agent,
        "way":new.way,"fixed_token":new.client.by_token()});
    audit(store, conn, "outside_connection_created", &detail).await
}

/// The one token of a fixed-token connection: an access token that works as long as the
/// connection and is never renewed.
pub(crate) async fn fixed_token(
    conn: &mut SqliteConnection,
    connection_id: &str,
    user: &str,
    expires_at: i64,
    now: i64,
) -> Result<String> {
    let token = new_token(FIXED);
    insert_token(
        conn,
        (ACCESS, &token),
        connection_id,
        user,
        None,
        expires_at,
        now,
    )
    .await?;
    Ok(token)
}

/// Tell the person that something was connected, in case it was not them. The connection
/// stands already, so a failure is only logged.
pub(crate) async fn announce(store: &StorageStore, user: &str, now: i64) {
    use webagent_accounts_host::group_accounts::GroupAccounts;
    use webagent_notifications_host_storage::UserNotices as _;
    let told: Result<()> = async {
        let accounts = GroupAccounts::of_user(store, user).await?;
        let notice = accounts
            .repository()
            .outside_agent_connected(user, now)
            .await?;
        let owner = store.for_user(user).await?;
        owner
            .add_notice("account_security", "warning", notice)
            .await
    }
    .await;
    if let Err(error) = told {
        tracing::warn!(%error, "could not announce a new outside connection");
    }
}

/// End the connection a used code made.
async fn end_of_code(store: &StorageStore, hash: &[u8], now: i64) -> Result<()> {
    let mut tx = store.app_pool.begin_with("BEGIN IMMEDIATE").await?;
    let id = sqlx::query_scalar::<_, Option<String>>(
        "SELECT connection_id FROM outside_tokens WHERE token_hash=?",
    )
    .bind(hash)
    .fetch_optional(&mut *tx)
    .await?
    .flatten();
    if let Some(id) = id {
        end_in(store, &mut tx, &id, EndReason::TokenReuse, now).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Renew a connection's tokens; its end never moves. The same token again within a minute gives
/// a second pair, because the first answer may have been lost. Of those pairs only the one
/// renewed first lives on: a renewal with the other, or with a token used longer ago, shows
/// that two parties hold this connection, and ends it.
pub async fn refresh(
    store: &StorageStore,
    sent: &Refresh<'_>,
    now: i64,
) -> Result<std::result::Result<Tokens, Refusal>> {
    let hash = digest(sent.token);
    let row = sqlx::query(&format!(
        "SELECT {COLUMNS} FROM outside_tokens t JOIN outside_connections c ON c.id=t.connection_id \
         WHERE t.token_hash=? AND t.kind=?"
    ))
    .bind(&hash)
    .bind(REFRESH)
    .fetch_optional(&store.app_pool)
    .await?;
    let Some(row) = row else {
        return Ok(Err(Refusal::InvalidGrant));
    };
    let connection = connection_of(store, &row)?;
    if connection.client.client_id != sent.client_id {
        return Ok(Err(Refusal::InvalidGrant));
    }
    if sent
        .resource
        .is_some_and(|resource| !same_resource(resource, &connection.resource))
    {
        return Ok(Err(Refusal::InvalidTarget));
    }
    let (id, user) = (connection.id.clone(), connection.user_id.clone());
    let expires_at = connection.expires_at;
    match standing(store, connection, now).await? {
        // A connection paused for its level or access keeps its tokens fresh for later.
        Standing::Open(_) | Standing::Paused(Pause::LevelOff | Pause::NoAccess) => {}
        Standing::Paused(Pause::AppOff) => return Ok(Err(Refusal::Unavailable)),
        Standing::Ended(_) => return Ok(Err(Refusal::InvalidGrant)),
    }

    let mut tx = store.app_pool.begin_with("BEGIN IMMEDIATE").await?;
    // Read again under the write lock: a cancel meanwhile deleted the row.
    let row = sqlx::query(
        "SELECT used_at,superseded_at,parent_hash,EXISTS(SELECT 1 FROM outside_tokens n \
             WHERE n.parent_hash=t.token_hash AND n.kind='refresh' AND n.used_at IS NOT NULL) \
             AS renewed_since \
         FROM outside_tokens t WHERE token_hash=?",
    )
    .bind(&hash)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(row) = row else {
        return Ok(Err(Refusal::InvalidGrant));
    };
    let used_at: Option<i64> = row.get("used_at");
    let two_holders = row.get::<Option<i64>, _>("superseded_at").is_some()
        || used_at.is_some_and(|at| now > at + RETRY_SECONDS || row.get("renewed_since"));
    if two_holders {
        end_in(store, &mut tx, &id, EndReason::TokenReuse, now).await?;
        tx.commit().await?;
        return Ok(Err(Refusal::InvalidGrant));
    }
    if used_at.is_none() {
        sqlx::query("UPDATE outside_tokens SET used_at=? WHERE token_hash=?")
            .bind(now)
            .bind(&hash)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "UPDATE outside_tokens SET superseded_at=? \
             WHERE parent_hash=? AND kind=? AND token_hash<>?",
        )
        .bind(now)
        .bind(row.get::<Option<Vec<u8>>, _>("parent_hash"))
        .bind(REFRESH)
        .bind(&hash)
        .execute(&mut *tx)
        .await?;
    }
    let tokens = new_pair(&mut tx, &id, &user, Some(&hash), expires_at, now).await?;
    tx.commit().await?;
    Ok(Ok(tokens))
}

/// The app gives its connection up, by either of its tokens. An unknown token is no error.
pub async fn revoke(store: &StorageStore, token: &str, now: i64) -> Result<()> {
    let mut tx = store.app_pool.begin_with("BEGIN IMMEDIATE").await?;
    let id = sqlx::query_scalar::<_, Option<String>>(
        "SELECT connection_id FROM outside_tokens WHERE token_hash=? AND kind<>?",
    )
    .bind(digest(token))
    .bind(CODE)
    .fetch_optional(&mut *tx)
    .await?
    .flatten();
    if let Some(id) = id {
        end_in(store, &mut tx, &id, EndReason::Client, now).await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn new_pair(
    conn: &mut SqliteConnection,
    connection_id: &str,
    user: &str,
    parent: Option<&[u8]>,
    connection_end: i64,
    now: i64,
) -> Result<Tokens> {
    let access_end = connection_end.min(now + ACCESS_SECONDS);
    let tokens = Tokens {
        access: new_token(ACCESS),
        refresh: new_token(REFRESH),
        expires_in: access_end - now,
    };
    for (kind, token, end) in [
        (ACCESS, &tokens.access, access_end),
        (REFRESH, &tokens.refresh, connection_end),
    ] {
        insert_token(conn, (kind, token), connection_id, user, parent, end, now).await?;
    }
    Ok(tokens)
}

async fn insert_token(
    conn: &mut SqliteConnection,
    (kind, token): (&str, &str),
    connection_id: &str,
    user: &str,
    parent: Option<&[u8]>,
    end: i64,
    now: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO outside_tokens(token_hash,kind,connection_id,user_id,created_at,\
         expires_at,parent_hash,value) VALUES(?,?,?,?,?,?,?,x'')",
    )
    .bind(digest(token))
    .bind(kind)
    .bind(connection_id)
    .bind(user)
    .bind(now)
    .bind(end)
    .bind(parent)
    .execute(conn)
    .await?;
    Ok(())
}
