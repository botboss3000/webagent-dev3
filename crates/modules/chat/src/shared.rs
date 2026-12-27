//! Shared conversation policy, access kinds, observer projection and app-plane directory/invitation repository.
use crate::RecordCodec;
use anyhow::{anyhow, bail, Result};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{Row, Sqlite, SqliteConnection, SqlitePool, Transaction};
use webagent_platform::secret::SecretBytes;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct SharedChatPolicy {
    pub shareable: bool,
    pub admin_view: bool,
    pub admin_join: bool,
    pub help: bool,
}

impl SharedChatPolicy {
    /// The policy in `value`, without `initial_active`: the retired setting for starting chats
    /// with the agent off, still stored in some agents and sent by pages opened before.
    pub fn read(mut value: Value) -> serde_json::Result<Self> {
        if let Some(fields) = value.as_object_mut() {
            fields.remove("initial_active");
        }
        serde_json::from_value(value)
    }

    /// [`Self::read`] for an optional request field.
    pub fn read_field<'de, D: serde::Deserializer<'de>>(
        field: D,
    ) -> std::result::Result<Option<Self>, D::Error> {
        Option::<Value>::deserialize(field)?
            .map(Self::read)
            .transpose()
            .map_err(serde::de::Error::custom)
    }
}

impl Default for SharedChatPolicy {
    fn default() -> Self {
        Self {
            shareable: false,
            admin_view: false,
            admin_join: false,
            help: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AccessKind {
    Owner,
    Participant,
    Observer,
}

#[derive(Debug)]
pub struct SessionAuthorityDenied;
impl std::fmt::Display for SessionAuthorityDenied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Conversation authority unavailable")
    }
}
impl std::error::Error for SessionAuthorityDenied {}

pub fn observer_projection(value: &mut Value) {
    if let Some(map) = value.as_object_mut() {
        for field in [
            "checkpoint",
            "input",
            "diagnostics",
            "pending",
            "approval",
            "approvals",
            "tool_calls",
            "context",
            "recovery",
        ] {
            map.remove(field);
        }
    }
}

/// The generation that fences this chat's runs. The agent answers in every chat: a chat left
/// switched off by the retired switch reads as active too.
pub fn participation_state(session: &Value) -> Value {
    let stored = &session["participation"];
    json!({"active":true,"revision":stored["revision"].as_u64().unwrap_or(0),
        "generation":stored["generation"].as_u64().unwrap_or(0)})
}

pub async fn require_participation_in<C: RecordCodec>(
    codec: &C,
    tx: &mut Transaction<'_, Sqlite>,
    run: &Value,
) -> Result<()> {
    let sid = run["session_id"]
        .as_str()
        .ok_or_else(|| anyhow!("Run session missing"))?;
    let session = codec
        .session_record_in(tx, sid)
        .await?
        .ok_or(sqlx::Error::RowNotFound)?;
    let current = participation_state(&session);
    if current["generation"].as_u64().unwrap_or(0)
        != run["participation_generation"].as_u64().unwrap_or(0)
    {
        return Err(anyhow!("Agent participation changed"));
    }
    Ok(())
}

/// The longest a link may work, and how long a dead one is kept, in seconds.
pub const LONGEST_LINK: u64 = 30 * 86400;

/// How many people a link `i` of `shared_invitations` let in. A link used before uses were
/// recorded one by one, or deleted with the account, has only `redeemed_by`.
const JOINS: &str = "((SELECT COUNT(*) FROM shared_invitation_uses u WHERE u.invitation_id=i.id)+(i.redeemed_by IS NOT NULL AND NOT EXISTS(SELECT 1 FROM shared_invitation_uses u WHERE u.invitation_id=i.id AND u.user_id=i.redeemed_by)))";

/// Links that can still let someone in, now or again: a used one-person link stays "used".
const REUSABLE: &str = "(max_joins>1 OR redeemed_by IS NULL)";

/// A link to make.
#[derive(Clone, Copy, Debug)]
pub struct NewLink<'a> {
    /// Repeating it gives the same link again.
    pub request_id: &'a str,
    /// Seconds it works.
    pub ttl: u64,
    /// People it lets in; 1 is a one-person link.
    pub max_joins: u32,
    /// Whether they see the whole chat or only the part from joining.
    pub whole_history: bool,
}
impl<'a> NewLink<'a> {
    /// A link for one person that shows the whole chat.
    pub fn one_person(request_id: &'a str, ttl: u64) -> Self {
        Self {
            request_id,
            ttl,
            max_joins: 1,
            whole_history: true,
        }
    }
}

/// A link somebody may use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invitation {
    pub id: String,
    pub session_id: String,
    pub issuer_id: String,
    pub whole_history: bool,
    pub max_joins: i64,
    pub places_left: i64,
}

/// A limit that stops a link from being made or used; its text is for the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvitationRefused {
    OpenLinksFull(u32),
    ChatFull,
}
impl std::fmt::Display for InvitationRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OpenLinksFull(1) => {
                f.write_str("This chat already has an open link. Turn it off first.")
            }
            Self::OpenLinksFull(most) => write!(
                f,
                "This chat already has {most} open links. Turn one off first."
            ),
            Self::ChatFull => f.write_str("This chat is full"),
        }
    }
}
impl std::error::Error for InvitationRefused {}

/// A link's row as one person meets it.
struct LinkRow {
    invitation: Invitation,
    revoked: bool,
    expires_at: i64,
    /// This person used it.
    used: bool,
    /// This person is in its chat.
    inside: bool,
}
impl LinkRow {
    fn admits(&self, now: u64) -> bool {
        if self.used && self.inside {
            return true;
        }
        let link = &self.invitation;
        !self.revoked
            && self.expires_at > now as i64
            && (link.places_left > 0 || (self.used && link.max_joins > 1))
    }
}

/// The link with `token` as `user` meets it, in one indexed statement.
async fn link_of(
    connection: &mut SqliteConnection,
    token: &str,
    user: &str,
) -> Result<Option<LinkRow>> {
    if token.len() != 64 {
        return Ok(None);
    }
    Ok(sqlx::query(&format!("SELECT id,session_id,issuer_id,whole_history,max_joins,revoked,expires_at,{JOINS} AS joins,(redeemed_by IS ? OR EXISTS(SELECT 1 FROM shared_invitation_uses u WHERE u.invitation_id=i.id AND u.user_id=?)) AS used,EXISTS(SELECT 1 FROM shared_participants p WHERE p.session_id=i.session_id AND p.user_id=?) AS inside FROM shared_invitations i WHERE token_hash=?"))
        .bind(user)
        .bind(user)
        .bind(user)
        .bind(token_hash(token))
        .fetch_optional(connection)
        .await?
        .map(|row| {
            let max_joins: i64 = row.get("max_joins");
            LinkRow {
                invitation: Invitation {
                    id: row.get("id"),
                    session_id: row.get("session_id"),
                    issuer_id: row.get("issuer_id"),
                    whole_history: row.get("whole_history"),
                    max_joins,
                    places_left: (max_joins - row.get::<i64, _>("joins")).max(0),
                },
                revoked: row.get("revoked"),
                expires_at: row.get("expires_at"),
                used: row.get("used"),
                inside: row.get("inside"),
            }
        }))
}

fn token_hash(token: &str) -> String {
    format!("{:x}", Sha256::digest(token.as_bytes()))
}

/// The token of a link: HMAC-SHA256 over its row, so the same link always has the same token and
/// no plaintext token is kept.
fn link_token(
    secret: &SecretBytes,
    id: &str,
    sid: &str,
    issuer: &str,
    request: &str,
    expires: i64,
) -> Result<String> {
    let mut inner = SecretBytes::new(vec![0x36u8; 64]);
    let mut outer = SecretBytes::new(vec![0x5cu8; 64]);
    for (i, b) in secret.expose().iter().enumerate() {
        inner.expose_mut()[i] ^= b;
        outer.expose_mut()[i] ^= b;
    }
    let mut hash = Sha256::new();
    hash.update(inner.expose());
    hash.update(serde_json::to_vec(&json!([
        "shared-chat-invitation-v1",
        id,
        sid,
        issuer,
        request,
        expires
    ]))?);
    let mut result = Sha256::new();
    result.update(outer.expose());
    result.update(hash.finalize());
    Ok(hex::encode(result.finalize()))
}

/// App-plane shared session directory, participants, invitations and observation audit.
pub struct DirectoryRepository<'a, C: RecordCodec> {
    app_pool: &'a SqlitePool,
    codec: &'a C,
}

impl<'a, C: RecordCodec> DirectoryRepository<'a, C> {
    pub fn new(app_pool: &'a SqlitePool, codec: &'a C) -> Self {
        Self { app_pool, codec }
    }

    /// Create the directory tables once per database file in this process: every directory
    /// read calls this, several times per request and per open conversation stream check.
    pub async fn schema(&self) -> Result<()> {
        use std::collections::HashSet;
        use std::path::PathBuf;
        use std::sync::{Mutex, OnceLock};
        static READY: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
        let file = self.app_pool.connect_options().get_filename().to_owned();
        // In-memory databases (tests) can share one name, so they are never remembered.
        let remember = !file.as_os_str().is_empty() && file.as_os_str() != ":memory:";
        let ready = READY.get_or_init(Default::default);
        if remember && ready.lock().unwrap().contains(&file) {
            return Ok(());
        }
        sqlx::raw_sql(
            "CREATE TABLE IF NOT EXISTS shared_sessions(session_id TEXT PRIMARY KEY,owner_id TEXT NOT NULL,agent_id TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS shared_participants(session_id TEXT NOT NULL,user_id TEXT NOT NULL,joined_at INTEGER NOT NULL,PRIMARY KEY(session_id,user_id));
 CREATE TABLE IF NOT EXISTS shared_invitations(id TEXT PRIMARY KEY,session_id TEXT NOT NULL,token_hash TEXT NOT NULL UNIQUE,issuer_id TEXT NOT NULL,request_id TEXT NOT NULL,expires_at INTEGER NOT NULL,requested_ttl INTEGER NOT NULL,redeemed_by TEXT,revoked INTEGER NOT NULL DEFAULT 0,max_joins INTEGER NOT NULL DEFAULT 1,whole_history INTEGER NOT NULL DEFAULT 1,created_at INTEGER NOT NULL DEFAULT 0,UNIQUE(session_id,issuer_id,request_id));
 CREATE TABLE IF NOT EXISTS shared_invitation_uses(invitation_id TEXT NOT NULL,user_id TEXT NOT NULL,used_at INTEGER NOT NULL,PRIMARY KEY(invitation_id,user_id));
 CREATE TABLE IF NOT EXISTS shared_observation_audit(session_id TEXT NOT NULL,actor_id TEXT NOT NULL,observed_at INTEGER NOT NULL);",
        )
        .execute(self.app_pool)
        .await?;
        self.invitation_columns().await?;
        if remember {
            ready.lock().unwrap().insert(file);
        }
        Ok(())
    }

    /// Adds what a links table made before group links lacks. Its rows stay valid: links for one
    /// person that show the whole chat.
    async fn invitation_columns(&self) -> Result<()> {
        const COLUMNS: [(&str, i64); 3] =
            [("max_joins", 1), ("whole_history", 1), ("created_at", 0)];
        const PRESENT: &str = "SELECT name FROM pragma_table_info('shared_invitations')";
        let present: Vec<String> = sqlx::query_scalar(PRESENT).fetch_all(self.app_pool).await?;
        if COLUMNS
            .iter()
            .all(|(name, _)| present.iter().any(|p| p == name))
        {
            return Ok(());
        }
        // Read again under the writer's lock: another process may be adding them now.
        let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        let present: Vec<String> = sqlx::query_scalar(PRESENT).fetch_all(&mut *tx).await?;
        for (name, default) in COLUMNS {
            if !present.iter().any(|p| p == name) {
                sqlx::query(&format!(
                    "ALTER TABLE shared_invitations ADD COLUMN {name} INTEGER NOT NULL DEFAULT {default}"
                ))
                .execute(&mut *tx)
                .await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn register_session(&self, owner: &str, sid: &str, agent: &str) -> Result<()> {
        if !webagent_access::valid_id(owner)
            || sid.is_empty()
            || sid.len() > 128
            || !webagent_access::valid_agent_id(agent)
        {
            bail!("Invalid shared session");
        }
        self.schema().await?;
        sqlx::query("INSERT OR IGNORE INTO shared_sessions VALUES(?,?,?)")
            .bind(sid)
            .bind(owner)
            .bind(agent)
            .execute(self.app_pool)
            .await?;
        let dir = self.directory(sid).await?.unwrap();
        if dir["owner_id"] != owner || dir["agent_id"] != agent {
            bail!("Session directory conflict");
        }
        Ok(())
    }

    pub async fn directory(&self, sid: &str) -> Result<Option<Value>> {
        self.schema().await?;
        Ok(
            sqlx::query("SELECT owner_id,agent_id FROM shared_sessions WHERE session_id=?")
                .bind(sid)
                .fetch_optional(self.app_pool)
                .await?
                .map(|r| {
                    json!({
                        "session_id": sid,
                        "owner_id": r.get::<String, _>("owner_id"),
                        "agent_id": r.get::<String, _>("agent_id")
                    })
                }),
        )
    }

    pub async fn is_participant(&self, sid: &str, user: &str) -> Result<bool> {
        self.schema().await?;
        Ok(sqlx::query_scalar::<_, i64>(
            "SELECT 1 FROM shared_participants WHERE session_id=? AND user_id=?",
        )
        .bind(sid)
        .bind(user)
        .fetch_optional(self.app_pool)
        .await?
        .is_some())
    }

    /// The chat's owner, its agent and whether `user` has a participant row there, in one
    /// statement. `None` when the chat is not in the directory.
    pub async fn standing(&self, sid: &str, user: &str) -> Result<Option<(String, String, bool)>> {
        self.schema().await?;
        Ok(sqlx::query_as::<_, (String, String, bool)>(
            "SELECT owner_id,agent_id,EXISTS(SELECT 1 FROM shared_participants p WHERE p.session_id=s.session_id AND p.user_id=?) FROM shared_sessions s WHERE s.session_id=?",
        )
        .bind(user)
        .bind(sid)
        .fetch_optional(self.app_pool)
        .await?)
    }

    /// Takes `user` out of the chat; true when they had a row. The owner is never taken out.
    /// `revoke_all` also turns off every link of the chat that could let someone in, in the same
    /// transaction, so a removed person holding one cannot come back with it; otherwise only the
    /// links `user` made.
    pub async fn leave(&self, sid: &str, user: &str, revoke_all: bool) -> Result<bool> {
        self.schema().await?;
        let mut tx = self.app_pool.begin().await?;
        let left = sqlx::query("DELETE FROM shared_participants WHERE session_id=? AND user_id=? AND user_id NOT IN (SELECT owner_id FROM shared_sessions WHERE session_id=?)")
            .bind(sid)
            .bind(user)
            .bind(sid)
            .execute(&mut *tx)
            .await?
            .rows_affected()
            == 1;
        sqlx::query(&format!(
            "UPDATE shared_invitations SET revoked=1 WHERE session_id=? AND (? OR issuer_id=?) AND {REUSABLE}"
        ))
        .bind(sid)
        .bind(revoke_all)
        .bind(user)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(left)
    }

    /// The chats of `owner` that somebody else has joined, whether or not their agents still
    /// allow sharing.
    pub async fn joined_chats(&self, owner: &str) -> Result<std::collections::HashSet<String>> {
        self.schema().await?;
        Ok(sqlx::query_scalar::<_, String>(
            "SELECT DISTINCT p.session_id FROM shared_sessions s JOIN shared_participants p ON p.session_id=s.session_id WHERE s.owner_id=? AND p.user_id<>s.owner_id",
        )
        .bind(owner)
        .fetch_all(self.app_pool)
        .await?
        .into_iter()
        .collect())
    }

    /// How many people other than the owner are in chats of `agent`, and in how many chats.
    pub async fn people_of_agent(&self, agent: &str) -> Result<(i64, i64)> {
        self.schema().await?;
        Ok(sqlx::query_as::<_, (i64, i64)>(
            "SELECT COUNT(DISTINCT p.user_id),COUNT(DISTINCT p.session_id) FROM shared_participants p JOIN shared_sessions s ON s.session_id=p.session_id WHERE s.agent_id=? AND p.user_id<>s.owner_id",
        )
        .bind(agent)
        .fetch_one(self.app_pool)
        .await?)
    }

    pub async fn sessions_for(&self, user: &str) -> Result<Vec<Value>> {
        self.schema().await?;
        Ok(sqlx::query("SELECT s.session_id,s.owner_id,s.agent_id FROM shared_sessions s WHERE s.owner_id=? OR EXISTS(SELECT 1 FROM shared_participants p WHERE p.session_id=s.session_id AND p.user_id=?) ORDER BY s.session_id")
            .bind(user)
            .bind(user)
            .fetch_all(self.app_pool)
            .await?
            .into_iter()
            .map(|r| json!({
                "session_id": r.get::<String, _>("session_id"),
                "owner_id": r.get::<String, _>("owner_id"),
                "agent_id": r.get::<String, _>("agent_id")
            }))
            .collect())
    }

    pub async fn all_sessions(&self) -> Result<Vec<Value>> {
        self.schema().await?;
        Ok(sqlx::query(
            "SELECT session_id,owner_id,agent_id FROM shared_sessions ORDER BY session_id LIMIT 1000",
        )
        .fetch_all(self.app_pool)
        .await?
        .into_iter()
        .map(|r| {
            json!({
                "session_id": r.get::<String, _>("session_id"),
                "owner_id": r.get::<String, _>("owner_id"),
                "agent_id": r.get::<String, _>("agent_id")
            })
        })
        .collect())
    }

    pub async fn participants(&self, sid: &str) -> Result<Vec<Value>> {
        self.schema().await?;
        let dir = self
            .directory(sid)
            .await?
            .ok_or_else(|| anyhow!("Session not found"))?;
        let mut members = vec![json!({"user_id":dir["owner_id"],"role":"owner"})];
        for r in sqlx::query("SELECT user_id,joined_at FROM shared_participants WHERE session_id=? ORDER BY joined_at,user_id")
            .bind(sid)
            .fetch_all(self.app_pool)
            .await?
        {
            members.push(json!({
                "user_id": r.get::<String, _>("user_id"),
                "joined_at": r.get::<i64, _>("joined_at"),
                "role": "participant"
            }));
        }
        Ok(members)
    }

    pub async fn join(&self, sid: &str, user: &str, now: u64) -> Result<bool> {
        self.schema().await?;
        let directory = self
            .directory(sid)
            .await?
            .ok_or_else(|| anyhow!("Session not found"))?;
        if directory["owner_id"] == user {
            return Ok(false);
        }
        Ok(sqlx::query(
            "INSERT OR IGNORE INTO shared_participants(session_id,user_id,joined_at) VALUES(?,?,?)",
        )
        .bind(sid)
        .bind(user)
        .bind(now as i64)
        .execute(self.app_pool)
        .await?
        .rows_affected()
            == 1)
    }

    /// The sealed key the link tokens are made with; `None` before the first link was made.
    async fn invitation_key(
        &self,
        connection: &mut SqliteConnection,
    ) -> Result<Option<SecretBytes>> {
        let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>(
            "SELECT value FROM docs WHERE key='shared_invitation_key'",
        )
        .fetch_optional(connection)
        .await?
        else {
            return Ok(None);
        };
        let secret = self.codec.unseal(&raw)?;
        // The decoded key and the pads made from it are wiped when dropped.
        let secret = SecretBytes::new(hex::decode(
            secret
                .as_str()
                .ok_or_else(|| anyhow!("Invalid invitation key"))?,
        )?);
        if secret.len() != 32 {
            bail!("Invalid invitation key");
        }
        Ok(Some(secret))
    }

    /// Makes a link to the chat for `issuer`, or gives the same one again when `link.request_id`
    /// repeats. At most `open_max` links of a chat work at the same time
    /// ([`InvitationRefused::OpenLinksFull`]). Links dead for 30 days are deleted here.
    pub async fn invite_issue(
        &self,
        sid: &str,
        issuer: &str,
        link: &NewLink<'_>,
        open_max: u32,
        now: u64,
    ) -> Result<Value> {
        self.schema().await?;
        let request = link.request_id;
        if request.is_empty()
            || request.len() > 128
            || link.ttl == 0
            || link.ttl > LONGEST_LINK
            || link.max_joins == 0
        {
            bail!("Invalid invitation");
        }
        // Reserve the app writer before key initialization and receipt lookup.
        let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        let mut random = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut random);
        sqlx::query("INSERT OR IGNORE INTO docs(key,value) VALUES('shared_invitation_key',?)")
            .bind(self.codec.seal(&json!(hex::encode(random)))?)
            .execute(&mut *tx)
            .await?;
        let secret = self
            .invitation_key(&mut tx)
            .await?
            .ok_or_else(|| anyhow!("Invalid invitation key"))?;
        let existing = sqlx::query("SELECT id,expires_at,requested_ttl,max_joins,whole_history FROM shared_invitations WHERE session_id=? AND issuer_id=? AND request_id=?")
            .bind(sid)
            .bind(issuer)
            .bind(request)
            .fetch_optional(&mut *tx)
            .await?;
        let (id, expires) = if let Some(row) = existing {
            if row.get::<i64, _>("requested_ttl") != link.ttl as i64
                || row.get::<i64, _>("max_joins") != i64::from(link.max_joins)
                || row.get::<bool, _>("whole_history") != link.whole_history
            {
                bail!("Invitation request ID reused with different input");
            }
            (row.get::<String, _>("id"), row.get::<i64, _>("expires_at"))
        } else {
            let dead = now.saturating_sub(LONGEST_LINK) as i64;
            sqlx::query("DELETE FROM shared_invitation_uses WHERE invitation_id IN (SELECT id FROM shared_invitations WHERE session_id=? AND expires_at<=?)")
                .bind(sid)
                .bind(dead)
                .execute(&mut *tx)
                .await?;
            sqlx::query("DELETE FROM shared_invitations WHERE session_id=? AND expires_at<=?")
                .bind(sid)
                .bind(dead)
                .execute(&mut *tx)
                .await?;
            let open: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM shared_invitations i WHERE session_id=? AND revoked=0 AND expires_at>? AND {JOINS}<max_joins"))
                .bind(sid)
                .bind(now as i64)
                .fetch_one(&mut *tx)
                .await?;
            if open >= i64::from(open_max) {
                return Err(InvitationRefused::OpenLinksFull(open_max).into());
            }
            (
                uuid::Uuid::new_v4().to_string(),
                now.checked_add(link.ttl)
                    .ok_or_else(|| anyhow!("Expiration overflow"))? as i64,
            )
        };
        let token = link_token(&secret, &id, sid, issuer, request, expires)?;
        sqlx::query("INSERT OR IGNORE INTO shared_invitations(id,session_id,token_hash,issuer_id,request_id,expires_at,requested_ttl,max_joins,whole_history,created_at) VALUES(?,?,?,?,?,?,?,?,?,?)")
            .bind(&id)
            .bind(sid)
            .bind(token_hash(&token))
            .bind(issuer)
            .bind(request)
            .bind(expires)
            .bind(link.ttl as i64)
            .bind(i64::from(link.max_joins))
            .bind(link.whole_history)
            .bind(now as i64)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(
            json!({"id":id,"token":token,"expires_at":expires,"max_joins":link.max_joins,"whole_history":link.whole_history}),
        )
    }

    /// Who made link `id` of the chat and its token, made again from the row: the token itself is
    /// never stored. `None` when the link is unknown or lets nobody else in.
    pub async fn invite_token(
        &self,
        sid: &str,
        id: &str,
        now: u64,
    ) -> Result<Option<(String, String)>> {
        self.schema().await?;
        let mut connection = self.app_pool.acquire().await?;
        let Some(row) = sqlx::query(&format!("SELECT token_hash,issuer_id,request_id,expires_at FROM shared_invitations i WHERE session_id=? AND id=? AND revoked=0 AND expires_at>? AND {JOINS}<max_joins"))
            .bind(sid)
            .bind(id)
            .bind(now as i64)
            .fetch_optional(&mut *connection)
            .await?
        else {
            return Ok(None);
        };
        let Some(secret) = self.invitation_key(&mut connection).await? else {
            return Ok(None);
        };
        let issuer: String = row.get("issuer_id");
        let token = link_token(
            &secret,
            id,
            sid,
            &issuer,
            &row.get::<String, _>("request_id"),
            row.get("expires_at"),
        )?;
        Ok((token_hash(&token) == row.get::<String, _>("token_hash")).then_some((issuer, token)))
    }

    /// The chat's links, newest expiry first, never with a token. `issuer`: only theirs.
    pub async fn invites(&self, sid: &str, issuer: Option<&str>, now: u64) -> Result<Vec<Value>> {
        self.schema().await?;
        Ok(sqlx::query(&format!("SELECT id,issuer_id,expires_at,created_at,max_joins,whole_history,revoked,{JOINS} AS joins FROM shared_invitations i WHERE session_id=? AND (? IS NULL OR issuer_id=?) ORDER BY expires_at DESC,id LIMIT 200"))
            .bind(sid)
            .bind(issuer)
            .bind(issuer)
            .fetch_all(self.app_pool)
            .await?
            .into_iter()
            .map(|r| {
                let (joins, max) = (r.get::<i64, _>("joins"), r.get::<i64, _>("max_joins"));
                let expires = r.get::<i64, _>("expires_at");
                let state = if r.get::<bool, _>("revoked") {
                    "off"
                } else if expires <= now as i64 {
                    "expired"
                } else if joins >= max {
                    "used"
                } else {
                    "open"
                };
                json!({
                    "id": r.get::<String, _>("id"),
                    "issuer_id": r.get::<String, _>("issuer_id"),
                    "max_joins": max,
                    "joins": joins,
                    "whole_history": r.get::<bool, _>("whole_history"),
                    "created_at": r.get::<i64, _>("created_at"),
                    "expires_at": expires,
                    "state": state
                })
            })
            .collect())
    }

    /// The link `user` (empty: somebody not signed in) may enter with `token`: one that works and
    /// has a place left, a group link they used before, or the one they used while they are still
    /// in the chat (a retry).
    pub async fn invite_session_for(
        &self,
        token: &str,
        user: &str,
        now: u64,
    ) -> Result<Option<Invitation>> {
        self.schema().await?;
        let mut connection = self.app_pool.acquire().await?;
        Ok(link_of(&mut connection, token, user)
            .await?
            .filter(|link| link.admits(now))
            .map(|link| link.invitation))
    }

    /// Lets `user` in with `token`: the check, the place they take and their row in the chat are
    /// one transaction, so a link never lets in more than its number. True when they came in,
    /// false when they were in already, which uses no place. At most `people_max` people are in a
    /// chat at once ([`InvitationRefused::ChatFull`]).
    pub async fn invite_redeem(
        &self,
        token: &str,
        user: &str,
        people_max: u32,
        now: u64,
    ) -> Result<(String, bool)> {
        self.schema().await?;
        let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        let link = link_of(&mut tx, token, user)
            .await?
            .ok_or_else(|| anyhow!("Invalid invitation"))?;
        if !link.admits(now) {
            bail!("Invitation expired or used");
        }
        let Invitation {
            id,
            session_id: sid,
            max_joins,
            ..
        } = link.invitation;
        if link.inside {
            return Ok((sid, false));
        }
        let people: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM shared_participants WHERE session_id=?")
                .bind(&sid)
                .fetch_one(&mut *tx)
                .await?;
        if people >= i64::from(people_max) {
            return Err(InvitationRefused::ChatFull.into());
        }
        sqlx::query("INSERT OR IGNORE INTO shared_invitation_uses(invitation_id,user_id,used_at) VALUES(?,?,?)")
            .bind(&id)
            .bind(user)
            .bind(now as i64)
            .execute(&mut *tx)
            .await?;
        if max_joins == 1 {
            // What the release before group links reads, so going back to it keeps the link used.
            sqlx::query("UPDATE shared_invitations SET redeemed_by=? WHERE id=?")
                .bind(user)
                .bind(&id)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("INSERT INTO shared_participants(session_id,user_id,joined_at) VALUES(?,?,?)")
            .bind(&sid)
            .bind(user)
            .bind(now as i64)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok((sid, true))
    }

    /// Turns link `id` of the chat off, whatever its uses; people who joined stay. `issuer`: only
    /// if they made it. False when there is no such link.
    pub async fn invite_revoke(&self, sid: &str, id: &str, issuer: Option<&str>) -> Result<bool> {
        self.schema().await?;
        Ok(sqlx::query(
            "UPDATE shared_invitations SET revoked=1 WHERE session_id=? AND id=? AND (? IS NULL OR issuer_id=?)",
        )
        .bind(sid)
        .bind(id)
        .bind(issuer)
        .bind(issuer)
        .execute(self.app_pool)
        .await?
        .rows_affected()
            == 1)
    }

    /// Turns off every link of the chat that somebody other than `owner` made.
    pub async fn revoke_invites_of_others(&self, sid: &str, owner: &str) -> Result<()> {
        self.schema().await?;
        sqlx::query(&format!(
            "UPDATE shared_invitations SET revoked=1 WHERE session_id=? AND issuer_id<>? AND {REUSABLE}"
        ))
        .bind(sid)
        .bind(owner)
        .execute(self.app_pool)
        .await?;
        Ok(())
    }

    /// Deletes who was in a deleted chat, its links and its audit rows; repeating it changes
    /// nothing. The directory row stays: the delete receipt and other modules' triggers use it.
    pub async fn forget_chat(&self, sid: &str) -> Result<()> {
        self.schema().await?;
        let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        for sql in [
            "DELETE FROM shared_invitation_uses WHERE invitation_id IN (SELECT id FROM shared_invitations WHERE session_id=?)",
            "DELETE FROM shared_invitations WHERE session_id=?",
            "DELETE FROM shared_participants WHERE session_id=?",
            "DELETE FROM shared_observation_audit WHERE session_id=?",
        ] {
            sqlx::query(sql).bind(sid).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// The chats of others `user` is in: session id, owner, agent and when they joined.
    pub async fn joined_by(&self, user: &str) -> Result<Vec<(String, String, String, i64)>> {
        self.schema().await?;
        Ok(sqlx::query_as(
            "SELECT s.session_id,s.owner_id,s.agent_id,p.joined_at FROM shared_participants p JOIN shared_sessions s ON s.session_id=p.session_id WHERE p.user_id=? AND s.owner_id<>p.user_id",
        )
        .bind(user)
        .fetch_all(self.app_pool)
        .await?)
    }

    /// Takes a deleted account out of every chat it joined. What they wrote stays with the chat's
    /// owner; the chat's own record of them follows at its next change.
    pub async fn forget_person(&self, user: &str) -> Result<()> {
        self.schema().await?;
        let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        for sql in [
            "DELETE FROM shared_invitation_uses WHERE user_id=?",
            "DELETE FROM shared_participants WHERE user_id=?",
        ] {
            sqlx::query(sql).bind(user).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn observe_audit(&self, sid: &str, user: &str, now: u64) -> Result<()> {
        self.schema().await?;
        let mut tx = self.app_pool.begin().await?;
        sqlx::query("INSERT INTO shared_observation_audit VALUES(?,?,?)")
            .bind(sid)
            .bind(user)
            .bind(now as i64)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM shared_observation_audit WHERE observed_at<? OR rowid NOT IN (SELECT rowid FROM shared_observation_audit ORDER BY observed_at DESC,rowid DESC LIMIT 100000)")
            .bind(now.saturating_sub(30 * 86400) as i64)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
}
