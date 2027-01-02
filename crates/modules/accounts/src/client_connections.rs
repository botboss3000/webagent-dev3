//! A client's connection: how people signed in on the client's own website are recognized, its
//! signing keys, and what was refused lately (docs/website-sign-in.md).
//!
//! Only a client group has these tables. In the app's own accounts nobody is recognized this way.
use crate::{RecordCodec, Repository};
use anyhow::{anyhow, ensure, Result};
use appcore_client_pass::Key;
use serde_json::{json, Value};
use sqlx::{sqlite::SqliteRow, FromRow, Row, Sqlite, SqlitePool, Transaction};
use webagent_platform::secret::SecretBytes;

/// The tables of a client group's file beside those every file of accounts has.
pub(crate) const CLIENT_TABLES: [&str; 5] = [
    "client_file",
    "client_connections",
    "client_connection_keys",
    "client_identities",
    "client_sign_in_refusals",
];

/// Two, so a client can install a new key before the old one goes.
pub const KEYS_AT_MOST: i64 = 2;
/// A key's or a person's last use is written at most this often, in seconds.
pub(crate) const USE_WRITTEN_EVERY: i64 = 3600;
/// Equal refusals within this time share one entry, in seconds.
const REFUSALS_TOGETHER: i64 = 3600;
const REFUSALS_KEPT: i64 = 200;
const REFUSALS_KEPT_FOR: i64 = 30 * 86_400;

pub(crate) async fn schema(file: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS client_file(id INTEGER PRIMARY KEY CHECK(id=1),
            mark TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS client_connections(id TEXT PRIMARY KEY,
            kind TEXT NOT NULL UNIQUE,enabled INTEGER NOT NULL,epoch INTEGER NOT NULL,
            revision INTEGER NOT NULL,created_at INTEGER NOT NULL,updated_at INTEGER NOT NULL,
            restored_at INTEGER);
        CREATE TABLE IF NOT EXISTS client_connection_keys(kid TEXT PRIMARY KEY,
            connection_id TEXT NOT NULL REFERENCES client_connections(id),value BLOB NOT NULL,
            created_at INTEGER NOT NULL,last_used_at INTEGER);
        CREATE TABLE IF NOT EXISTS client_identities(connection_id TEXT NOT NULL,
            subject_lookup BLOB NOT NULL,user_id TEXT NOT NULL UNIQUE,value BLOB NOT NULL,
            created_at INTEGER NOT NULL,last_seen_at INTEGER NOT NULL,
            PRIMARY KEY(connection_id,subject_lookup)) WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS client_sign_in_refusals(id INTEGER PRIMARY KEY,
            connection_id TEXT NOT NULL,reason TEXT NOT NULL,origin TEXT NOT NULL,kid TEXT,
            first_at INTEGER NOT NULL,last_at INTEGER NOT NULL,repeats INTEGER NOT NULL);",
    )
    .execute(file)
    .await?;
    Ok(())
}

/// The connection by website pass. A group has at most one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Connection {
    /// Names the connection in a pass (`aud`). No secret.
    pub id: String,
    pub enabled: bool,
    /// Rises when the connection is switched off: what was let in before ends.
    pub epoch: i64,
    pub revision: i64,
    /// When a backup of the file was noticed: off since then, and keys that had been removed may be
    /// back. `None` again once the owner has switched the connection on.
    pub restored_at: Option<i64>,
}

impl FromRow<'_, SqliteRow> for Connection {
    fn from_row(row: &SqliteRow) -> sqlx::Result<Self> {
        Ok(Self {
            id: row.try_get("id")?,
            enabled: row.try_get("enabled")?,
            epoch: row.try_get("epoch")?,
            revision: row.try_get("revision")?,
            restored_at: row.try_get("restored_at")?,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConnectionKey {
    pub kid: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

impl FromRow<'_, SqliteRow> for ConnectionKey {
    fn from_row(row: &SqliteRow) -> sqlx::Result<Self> {
        Ok(Self {
            kid: row.try_get("kid")?,
            created_at: row.try_get("created_at")?,
            last_used_at: row.try_get("last_used_at")?,
        })
    }
}

/// One entry of the owner's list. Holds nothing from a pass but a key ID that is the connection's.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RefusedSignIn {
    pub reason: String,
    pub origin: String,
    pub kid: Option<String>,
    pub first_at: i64,
    pub last_at: i64,
    pub repeats: i64,
}

impl FromRow<'_, SqliteRow> for RefusedSignIn {
    fn from_row(row: &SqliteRow) -> sqlx::Result<Self> {
        Ok(Self {
            reason: row.try_get("reason")?,
            origin: row.try_get("origin")?,
            kid: row.try_get("kid")?,
            first_at: row.try_get("first_at")?,
            last_at: row.try_get("last_at")?,
            repeats: row.try_get("repeats")?,
        })
    }
}

/// Why the owner's change was not made.
#[derive(Debug, Eq, PartialEq)]
pub enum NotChanged {
    /// The owner saw an older state.
    Revision,
    /// There are two keys already.
    TooManyKeys,
    /// The connection has no such key.
    UnknownKey,
    /// Switched on without a key, nobody could sign in.
    NoKey,
}

const SELECT: &str =
    "SELECT id,enabled,epoch,revision,restored_at FROM client_connections WHERE kind='pass'";

impl<C: RecordCodec> Repository<'_, C> {
    fn clients_only(&self) -> Result<()> {
        ensure!(
            !self.is_app(),
            "The app's own accounts have no client connection"
        );
        Ok(())
    }

    /// Compares `mark`, which tells the file in use from every copy of it, with the one written at
    /// the last opening. Another one, or none beside a connection, means that a backup was put
    /// back: every connection goes off before anybody can use it, and the owner is told. One that
    /// was off gets the same, because its removed keys are back too, also when an earlier restore
    /// switched it off. Epoch and revision rise above every one given since the backup. Returns
    /// whether anything went that way.
    pub async fn notice_restored_file(&self, mark: &str) -> Result<bool> {
        self.clients_only()?;
        const MARK: &str = "SELECT mark FROM client_file WHERE id=1";
        let known: Option<String> = sqlx::query_scalar(MARK)
            .fetch_optional(self.accounts)
            .await?;
        if known.as_deref() == Some(mark) {
            return Ok(false);
        }
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        // Another program may have opened the file meanwhile.
        let known: Option<String> = sqlx::query_scalar(MARK).fetch_optional(&mut *tx).await?;
        if known.as_deref() == Some(mark) {
            return Ok(false);
        }
        let changed = sqlx::query(
            "UPDATE client_connections SET enabled=0,epoch=MAX(epoch+1,unixepoch()),
            revision=MAX(revision+1,unixepoch()),updated_at=unixepoch(),restored_at=unixepoch()",
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        sqlx::query("INSERT OR REPLACE INTO client_file(id,mark) VALUES(1,?)")
            .bind(mark)
            .execute(&mut *tx)
            .await?;
        if changed > 0 {
            crate::repository::audit(
                &mut tx,
                self,
                "client_pass_changed",
                &json!({"change": {"enabled": false, "restored": true}}),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(changed > 0)
    }

    /// `None`: nobody set one up in this group.
    pub async fn client_connection(&self) -> Result<Option<Connection>> {
        self.clients_only()?;
        Ok(sqlx::query_as(SELECT).fetch_optional(self.accounts).await?)
    }

    pub async fn connection_keys(&self, connection: &str) -> Result<Vec<ConnectionKey>> {
        self.clients_only()?;
        Ok(sqlx::query_as(
            "SELECT kid,created_at,last_used_at FROM client_connection_keys
            WHERE connection_id=? ORDER BY created_at,kid",
        )
        .bind(connection)
        .fetch_all(self.accounts)
        .await?)
    }

    /// The live key `kid` of `connection`; `None` when it has no such key.
    ///
    /// # Errors
    /// The stored key is damaged or belongs to another connection or ID.
    pub async fn signing_key(&self, connection: &str, kid: &str) -> Result<Option<Key>> {
        self.clients_only()?;
        let sealed: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT value FROM client_connection_keys WHERE kid=? AND connection_id=?",
        )
        .bind(kid)
        .bind(connection)
        .fetch_optional(self.accounts)
        .await?;
        let Some(sealed) = sealed else {
            return Ok(None);
        };
        let stored = self.unseal(&sealed)?;
        ensure!(
            stored["connection_id"] == connection && stored["kid"] == kid,
            "A website pass key was moved"
        );
        let secret = stored["secret"]
            .as_str()
            .ok_or_else(|| anyhow!("A website pass key is damaged"))?;
        let secret = SecretBytes::from(secret.to_owned());
        Ok(Some(Key::from_stored(
            kid.to_owned(),
            connection.to_owned(),
            secret,
        )?))
    }

    /// Makes a key, and with the first one the connection, switched off. The secret is in the
    /// answer and nowhere else in the clear.
    pub async fn add_connection_key(
        &self,
        now: i64,
    ) -> Result<std::result::Result<Key, NotChanged>> {
        self.clients_only()?;
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        let connection = match in_tx(&mut tx).await? {
            Some(connection) => connection.id,
            None => {
                let id = format!("site_{}", uuid::Uuid::new_v4().simple());
                sqlx::query(
                    "INSERT INTO client_connections(id,kind,enabled,epoch,revision,created_at,updated_at)
                    VALUES(?,'pass',0,0,0,?,?)",
                )
                .bind(&id)
                .bind(now)
                .bind(now)
                .execute(&mut *tx)
                .await?;
                id
            }
        };
        if keys_in(&mut tx, &connection).await? >= KEYS_AT_MOST {
            return Ok(Err(NotChanged::TooManyKeys));
        }
        let key = Key::generate(&connection)?;
        let secret = std::str::from_utf8(key.secret().expose())?;
        let sealed = self.seal(&json!({
            "connection_id": connection, "kid": key.id(), "secret": secret,
        }))?;
        sqlx::query(
            "INSERT INTO client_connection_keys(kid,connection_id,value,created_at) VALUES(?,?,?,?)",
        )
        .bind(key.id())
        .bind(&connection)
        .bind(sealed)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        self.connection_changed(&mut tx, &connection, &json!({"key_made": key.id()}), now)
            .await?;
        tx.commit().await?;
        Ok(Ok(key))
    }

    /// Whoever was let in by the key has to be let in again: every request looks for it. Without
    /// a key left the connection goes off.
    pub async fn remove_connection_key(
        &self,
        kid: &str,
        now: i64,
    ) -> Result<std::result::Result<(), NotChanged>> {
        self.clients_only()?;
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        let Some(connection) = in_tx(&mut tx).await? else {
            return Ok(Err(NotChanged::UnknownKey));
        };
        let removed =
            sqlx::query("DELETE FROM client_connection_keys WHERE kid=? AND connection_id=?")
                .bind(kid)
                .bind(&connection.id)
                .execute(&mut *tx)
                .await?;
        if removed.rows_affected() == 0 {
            return Ok(Err(NotChanged::UnknownKey));
        }
        if connection.enabled && keys_in(&mut tx, &connection.id).await? == 0 {
            switch_off(&mut tx, &connection.id).await?;
        }
        self.connection_changed(&mut tx, &connection.id, &json!({"key_removed": kid}), now)
            .await?;
        tx.commit().await?;
        Ok(Ok(()))
    }

    /// Switches the connection on or off, when it is still at `expected_revision`.
    pub async fn switch_connection(
        &self,
        enabled: bool,
        expected_revision: i64,
        now: i64,
    ) -> Result<std::result::Result<(), NotChanged>> {
        self.clients_only()?;
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        let Some(connection) = in_tx(&mut tx).await? else {
            return Ok(Err(NotChanged::NoKey));
        };
        if connection.revision != expected_revision {
            return Ok(Err(NotChanged::Revision));
        }
        if connection.enabled == enabled {
            return Ok(Ok(()));
        }
        if !enabled {
            switch_off(&mut tx, &connection.id).await?;
        } else if keys_in(&mut tx, &connection.id).await? == 0 {
            return Ok(Err(NotChanged::NoKey));
        } else {
            sqlx::query("UPDATE client_connections SET enabled=1,restored_at=NULL WHERE id=?")
                .bind(&connection.id)
                .execute(&mut *tx)
                .await?;
        }
        self.connection_changed(&mut tx, &connection.id, &json!({"enabled": enabled}), now)
            .await?;
        tx.commit().await?;
        Ok(Ok(()))
    }

    async fn connection_changed(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        connection: &str,
        what: &Value,
        now: i64,
    ) -> Result<()> {
        sqlx::query("UPDATE client_connections SET revision=revision+1,updated_at=? WHERE id=?")
            .bind(now)
            .bind(connection)
            .execute(&mut **tx)
            .await?;
        let entry = json!({"connection_id": connection, "change": what});
        crate::repository::audit(tx, self, "client_pass_changed", &entry).await
    }

    /// Whether somebody let in by `kid` at `epoch` still is: the connection is on, was not off in
    /// between, and has the key.
    pub async fn connection_holds(&self, connection: &str, epoch: i64, kid: &str) -> Result<bool> {
        self.clients_only()?;
        let mut db = self.accounts.acquire().await?;
        holds(&mut db, connection, epoch, kid).await
    }

    /// Adds a refused pass to the owner's list. `origin` is one of the agent's own websites; `kid`
    /// is kept only when it is this connection's, since anybody can make one up.
    pub async fn note_refused_sign_in(
        &self,
        connection: &str,
        reason: &str,
        origin: &str,
        kid: Option<&str>,
        now: i64,
    ) -> Result<()> {
        self.clients_only()?;
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        let kid: Option<String> = sqlx::query_scalar(
            "SELECT kid FROM client_connection_keys WHERE kid=? AND connection_id=?",
        )
        .bind(kid)
        .bind(connection)
        .fetch_optional(&mut *tx)
        .await?;
        let repeated = sqlx::query(
            "UPDATE client_sign_in_refusals SET last_at=?,repeats=repeats+1
            WHERE connection_id=? AND reason=? AND origin=? AND kid IS ? AND first_at>?",
        )
        .bind(now)
        .bind(connection)
        .bind(reason)
        .bind(origin)
        .bind(&kid)
        .bind(now - REFUSALS_TOGETHER)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if repeated == 0 {
            sqlx::query(
                "INSERT INTO client_sign_in_refusals
                (connection_id,reason,origin,kid,first_at,last_at,repeats) VALUES(?,?,?,?,?,?,1)",
            )
            .bind(connection)
            .bind(reason)
            .bind(origin)
            .bind(&kid)
            .bind(now)
            .bind(now)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "DELETE FROM client_sign_in_refusals WHERE last_at<=? OR id NOT IN
                (SELECT id FROM client_sign_in_refusals ORDER BY last_at DESC,id DESC LIMIT ?)",
            )
            .bind(now - REFUSALS_KEPT_FOR)
            .bind(REFUSALS_KEPT)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// The owner's list, newest first.
    pub async fn refused_sign_ins(&self, connection: &str, now: i64) -> Result<Vec<RefusedSignIn>> {
        self.clients_only()?;
        Ok(sqlx::query_as(
            "SELECT reason,origin,kid,first_at,last_at,repeats FROM client_sign_in_refusals
            WHERE connection_id=? AND last_at>? ORDER BY last_at DESC,id DESC",
        )
        .bind(connection)
        .bind(now - REFUSALS_KEPT_FOR)
        .fetch_all(self.accounts)
        .await?)
    }
}

async fn in_tx(tx: &mut Transaction<'_, Sqlite>) -> Result<Option<Connection>> {
    Ok(sqlx::query_as(SELECT).fetch_optional(&mut **tx).await?)
}

async fn keys_in(tx: &mut Transaction<'_, Sqlite>, connection: &str) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT COUNT(*) FROM client_connection_keys WHERE connection_id=?")
            .bind(connection)
            .fetch_one(&mut **tx)
            .await?,
    )
}

async fn switch_off(tx: &mut Transaction<'_, Sqlite>, connection: &str) -> Result<()> {
    sqlx::query("UPDATE client_connections SET enabled=0,epoch=epoch+1 WHERE id=?")
        .bind(connection)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// The operator's command after a backup was put back: switches every connection in `db` off and
/// forgets which file it was, so that the next opening treats it as a copy and tells the owner.
/// Returns how many were on.
pub(crate) async fn end_all(db: &mut sqlx::SqliteConnection) -> Result<u64> {
    let ended = sqlx::query(
        "UPDATE client_connections SET enabled=0,epoch=MAX(epoch+1,unixepoch()),
        revision=MAX(revision+1,unixepoch()) WHERE enabled=1",
    )
    .execute(&mut *db)
    .await?
    .rows_affected();
    sqlx::query("DELETE FROM client_file").execute(db).await?;
    Ok(ended)
}

pub(crate) async fn holds(
    db: &mut sqlx::SqliteConnection,
    connection: &str,
    epoch: i64,
    kid: &str,
) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM client_connections c JOIN client_connection_keys k
        ON k.connection_id=c.id WHERE c.id=? AND c.kind='pass' AND c.enabled=1 AND c.epoch=?
        AND k.kid=?)",
    )
    .bind(connection)
    .bind(epoch)
    .bind(kid)
    .fetch_one(db)
    .await?)
}

/// Writes the key's last use, at most once an hour.
pub(crate) async fn key_used(tx: &mut Transaction<'_, Sqlite>, kid: &str, now: i64) -> Result<()> {
    sqlx::query(
        "UPDATE client_connection_keys SET last_used_at=? WHERE kid=?
        AND (last_used_at IS NULL OR last_used_at<=?)",
    )
    .bind(now)
    .bind(kid)
    .bind(now - USE_WRITTEN_EVERY)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
