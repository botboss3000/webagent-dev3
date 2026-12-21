//! Encrypted Main Notes, one per user per agent, kept in the agent's database. A durable
//! journal bridges agent state and the user's conversations; its user-plane receipt makes
//! interrupted transitions replayable. The agent owner's notes keep the original keys
//! (`main_chat`, ...); every other user's carry their id. Settings (on/off, names, write
//! mode, context size, guidance overrides) are the agent's: they live in the owner's state and
//! every other user reads them from there.
use super::*;
use crate::store::session::ChatSessionStoreExt;
/// The owner's notes, journal and emitted-version keys.
const KEY: &str = "main_chat";
const PENDING: &str = "main_chat_pending";
const EMITTED: &str = "main_notes_emitted";
/// One user's Main Notes keys in the agent's database.
pub(crate) struct NotesKeys {
    state: String,
    pending: String,
    emitted: String,
    /// The user owns the agent (their state also holds the agent's settings).
    owner: bool,
}
/// The plain (user, agent) index of non-owners' Main Chats in `app.db`; idempotent.
async fn main_chat_users_schema(pool: &sqlx::SqlitePool) -> Result<()> {
    sqlx::query("CREATE TABLE IF NOT EXISTS main_chat_users(user_id TEXT NOT NULL,agent_id TEXT NOT NULL,PRIMARY KEY(user_id,agent_id)) WITHOUT ROWID")
        .execute(pool)
        .await?;
    Ok(())
}
/// Agent settings every user's notes follow: copied from the owner's state on each read.
const AGENT_FIELDS: [&str; 2] = ["settings", "skill_overrides"];
/// Store methods of this file as a root-local extension trait (root split S1): the root's
/// `Store` can become a plain alias of the storage handle once no inherent impl remains.
pub(crate) trait MainNotesStoreExt {
    async fn notes_keys(&self) -> Result<NotesKeys>;
    async fn agent_settings_into(&self, keys: &NotesKeys, state: &mut Value) -> Result<()>;
    async fn main_chat_user(&self) -> Result<Store>;
    async fn main_chat_raw(&self, key: &str) -> Result<Option<Value>>;
    async fn main_chat_owner(&self) -> Result<Store>;
    async fn index_main_chat_user(&self, agent: &str) -> Result<()>;
    async fn reconcile_main_chat(&self) -> Result<()>;
    async fn emit_main_notes(&self, keys: &NotesKeys) -> Result<()>;
    async fn main_chat_change<F>(
        &self,
        expected: u64,
        request: &str,
        fingerprint: &str,
        extra: Vec<(String, Value)>,
        change: F,
    ) -> Result<Value>
    where
        F: FnOnce(&mut Value) -> Result<Value>;
    /// The agents whose Main Notes this user has: the ones they own and the ones they opened
    /// a Main Chat with (`main_chat_users`).
    async fn main_chat_agent_ids(&self) -> Result<Vec<String>>;
    async fn main_chat_state(&self) -> Result<Value>;
}
impl MainNotesStoreExt for Store {
    /// This user's notes keys for the bound agent (one indexed read of the agent's owner).
    async fn notes_keys(&self) -> Result<NotesKeys> {
        let owner: String = sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
            .bind(&self.agent_id)
            .fetch_one(&self.app_pool)
            .await?;
        Ok(if owner == self.user_id {
            NotesKeys {
                state: KEY.into(),
                pending: PENDING.into(),
                emitted: EMITTED.into(),
                owner: true,
            }
        } else {
            NotesKeys {
                state: format!("{KEY}:user:{}", self.user_id),
                pending: format!("{PENDING}:user:{}", self.user_id),
                emitted: format!("{EMITTED}:user:{}", self.user_id),
                owner: false,
            }
        })
    }
    /// Give a non-owner's `state` the agent's settings from the owner's state (defaults when
    /// the owner has none yet).
    async fn agent_settings_into(&self, keys: &NotesKeys, state: &mut Value) -> Result<()> {
        if keys.owner {
            return Ok(());
        }
        let owner = self
            .main_chat_raw(KEY)
            .await?
            .unwrap_or_else(webagent_chat::main_chat::empty);
        for field in AGENT_FIELDS {
            state[field] = owner[field].clone();
        }
        Ok(())
    }
    /// The calling user's own store: where their Main Chat session and receipts live.
    async fn main_chat_user(&self) -> Result<Self> {
        self.for_user(&self.user_id).await
    }
    async fn main_chat_raw(&self, key: &str) -> Result<Option<Value>> {
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(key)
            .fetch_optional(&self.agent_pool)
            .await?;
        raw.map(|v| self.unseal(&v)).transpose()
    }
    async fn main_chat_owner(&self) -> Result<Self> {
        let owner: String = sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
            .bind(&self.agent_id)
            .fetch_one(&self.app_pool)
            .await?;
        self.for_user(&owner).await
    }

    /// Record that this user has a Main Chat with `agent` (ids only), so the notes review
    /// visits it.
    async fn index_main_chat_user(&self, agent: &str) -> Result<()> {
        main_chat_users_schema(&self.app_pool).await?;
        sqlx::query("INSERT OR IGNORE INTO main_chat_users(user_id,agent_id) VALUES(?,?)")
            .bind(&self.user_id)
            .bind(agent)
            .execute(&self.app_pool)
            .await?;
        Ok(())
    }
    // Journal recovery has independent SQL transactions. Keep its future on
    // the heap rather than growing every model/context caller's async frame.

    async fn reconcile_main_chat(&self) -> Result<()> {
        let keys = self.notes_keys().await?;
        // Almost every call finds no pending journal: check with a plain read first, so a
        // model call does not take the agent database's write lock for nothing (staging new
        // notes notifications writes only when there are some). A transition not yet
        // committed stays invisible either way; its writer finishes it.
        let pending: Option<i64> = sqlx::query_scalar("SELECT 1 FROM docs WHERE key=? LIMIT 1")
            .bind(&keys.pending)
            .fetch_optional(&self.agent_pool)
            .await?;
        if pending.is_none() {
            return self.emit_main_notes(&keys).await;
        }
        let mut agent_tx = self.agent_pool.begin().await?;
        sqlx::query("UPDATE docs SET key=key WHERE key IN (?,?)")
            .bind(&keys.state)
            .bind(&keys.pending)
            .execute(&mut *agent_tx)
            .await?;
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(&keys.pending)
            .fetch_optional(&mut *agent_tx)
            .await?;
        if let Some(raw) = raw {
            let pending = self.unseal(&raw)?;
            let owner = self.main_chat_user().await?;
            let request = pending["request"]
                .as_str()
                .ok_or_else(|| anyhow!("Invalid Main Chat journal"))?;
            let receipt = format!("receipt:main_chat:{}:{request}", self.agent_id);
            let mut tx = owner.pool.begin().await?;
            sqlx::query("UPDATE docs SET key=key WHERE key=?")
                .bind(&receipt)
                .execute(&mut *tx)
                .await?;
            let done: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(&receipt)
                .fetch_optional(&mut *tx)
                .await?;
            if done.is_none() {
                for pair in pending["extra"].as_array().into_iter().flatten() {
                    let key = pair[0]
                        .as_str()
                        .ok_or_else(|| anyhow!("Invalid Main Chat journal key"))?;
                    if !key.starts_with("session:")
                        && !key.starts_with("session_mode:")
                        && !key.starts_with("session_ability_state:")
                    {
                        return Err(anyhow!("Invalid Main Chat initialization"));
                    }
                    let stored = if key.starts_with("session:") {
                        session::with_session_metadata(&pair[1], None)?
                    } else {
                        pair[1].clone()
                    };
                    sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
                        .bind(key)
                        .bind(owner.encode_user_record(&stored)?)
                        .execute(&mut *tx)
                        .await?;
                }
                if let Some(sid) = pending["previous_session"].as_str() {
                    let key = format!("session:{sid}");
                    let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                        .bind(&key)
                        .fetch_one(&mut *tx)
                        .await?;
                    let mut session = owner.unseal(&raw)?;
                    if session["metadata_revision"] != pending["expected_session_revision"]
                        || session["main_chat"] != true
                        || session["main_chat_agent_id"] != self.agent_id
                        || session["agent_id"] != self.agent_id
                    {
                        tx.rollback().await?;
                        sqlx::query("DELETE FROM docs WHERE key=?")
                            .bind(&keys.pending)
                            .execute(&mut *agent_tx)
                            .await?;
                        agent_tx.commit().await?;
                        return Err(anyhow!(
                            "Session metadata revision changed; reload before saving"
                        ));
                    }
                    session["title"] = pending["state"]["settings"]["chat_name"].clone();
                    let enabled = pending["state"]["settings"]["enabled"] == true;
                    session["main_chat"] = json!(enabled);
                    // A disabled Main Chat is archived, never promoted again; enabling creates
                    // a new session and earlier context comes only through a handoff.
                    let archived = !enabled && session["status"] != "archived";
                    if archived {
                        owner.cancel_session_work(&mut tx, sid).await?;
                        session["status"] = json!("archived");
                        session["archived_at"] = json!(webagent_host_core::now());
                        session["execution_epoch"] = json!(session["execution_epoch"]
                            .as_u64()
                            .unwrap_or(0)
                            .checked_add(1)
                            .ok_or_else(|| anyhow!("Session execution epoch exhausted"))?);
                    }
                    session["metadata_revision"] = json!(session["metadata_revision"]
                        .as_u64()
                        .unwrap_or(0)
                        .checked_add(1)
                        .ok_or_else(|| anyhow!("Session revision exhausted"))?);
                    session["auto_naming"] =
                        json!({"version":1,"stage":"locked","claim":null,"lease_until":0});
                    sqlx::query("UPDATE docs SET value=? WHERE key=?")
                        .bind(owner.encode_user_record(&session)?)
                        .bind(&key)
                        .execute(&mut *tx)
                        .await?;
                    let summary = json!({"session":owner.summary_in(&session)?});
                    sqlx::query(
                        "INSERT INTO events(session_id,kind,payload) VALUES(?,'session_updated',?)",
                    )
                    .bind(sid)
                    .bind(owner.encode_user_record(&summary)?)
                    .execute(&mut *tx)
                    .await?;
                    if archived {
                        sqlx::query(
                            "INSERT INTO events(session_id,kind,payload) VALUES(?,'session_archived',?)",
                        )
                        .bind(sid)
                        .bind(owner.encode_user_record(&summary)?)
                        .execute(&mut *tx)
                        .await?;
                    }
                }
                sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
                    .bind(&receipt)
                    .bind(owner.seal(&json!({"applied":true}))?)
                    .execute(&mut *tx)
                    .await?;
            }
            tx.commit().await?;
            if let Some(sid) = pending["state"]["session_id"].as_str() {
                owner
                    .register_shared_session(owner.current_user_id(), sid, &self.agent_id)
                    .await?;
            }
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value").bind(&keys.state).bind(self.seal(&pending["state"])?).execute(&mut *agent_tx).await?;
            sqlx::query("DELETE FROM docs WHERE key=?")
                .bind(&keys.pending)
                .execute(&mut *agent_tx)
                .await?;
        }
        agent_tx.commit().await?;
        self.emit_main_notes(&keys).await
    }
    /// The committed change log is the durable outbox. Notification staging dedups
    /// by agent/version; a crash before delivery remains recoverable on the next read.
    async fn emit_main_notes(&self, keys: &NotesKeys) -> Result<()> {
        let Some(state) = self.main_chat_raw(&keys.state).await? else {
            return Ok(());
        };
        let version = state["notes_version"].as_u64().unwrap_or(0);
        let through = self
            .main_chat_raw(&keys.emitted)
            .await?
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        if version <= through {
            return Ok(());
        }
        let owner = self.main_chat_user().await?;
        let sid = state["session_id"].as_str().unwrap_or("");
        let last = version.min(through.saturating_add(128));
        let mut tx = owner.pool.begin().await?;
        for version in through + 1..=last {
            owner
                .stage_notification(
                    &mut tx,
                    &format!("main_notes:{}:{version}", self.agent_id),
                    "main_notes.updated",
                    sid,
                    None,
                    Some(&version.to_string()),
                )
                .await?;
        }
        tx.commit().await?;
        let mut tx = self.agent_pool.begin().await?;
        sqlx::query("UPDATE docs SET key=key WHERE key=?")
            .bind(&keys.emitted)
            .execute(&mut *tx)
            .await?;
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(&keys.emitted)
            .fetch_optional(&mut *tx)
            .await?;
        let before = raw
            .map(|v| self.unseal(&v))
            .transpose()?
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value").bind(&keys.emitted).bind(self.seal(&json!(last.max(before)))?).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }
    async fn main_chat_change<F>(
        &self,
        expected: u64,
        request: &str,
        fingerprint: &str,
        extra: Vec<(String, Value)>,
        change: F,
    ) -> Result<Value>
    where
        F: FnOnce(&mut Value) -> Result<Value>,
    {
        Box::pin(self.reconcile_main_chat()).await?;
        let keys = self.notes_keys().await?;
        let mut tx = self.agent_pool.begin().await?;
        sqlx::query("UPDATE docs SET key=key WHERE key IN (?,?)")
            .bind(&keys.state)
            .bind(&keys.pending)
            .execute(&mut *tx)
            .await?;
        if sqlx::query_scalar::<_, i64>("SELECT count(*) FROM docs WHERE key=?")
            .bind(&keys.pending)
            .fetch_one(&mut *tx)
            .await?
            > 0
        {
            return Err(anyhow!(
                "Main Chat transition in progress; retry the same request"
            ));
        }
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(&keys.state)
            .fetch_optional(&mut *tx)
            .await?;
        let mut state = raw
            .map(|v| self.unseal(&v))
            .transpose()?
            .unwrap_or_else(webagent_chat::main_chat::empty);
        state["agent_id"] = json!(self.agent_id);
        // A non-owner's change runs under the agent's current settings (write mode ...); the
        // copy saved with their notes is only ever replaced on the next read.
        self.agent_settings_into(&keys, &mut state).await?;
        if let Some(receipt) = state["receipts"].get(request) {
            if receipt["digest"] != fingerprint {
                return Err(anyhow!("Request identifier reused"));
            }
            return Ok(receipt["result"].clone());
        }
        if state["revision"].as_u64() != Some(expected) {
            return Err(anyhow!("Main Notes revision changed"));
        }
        if state["receipts"]
            .as_object()
            .is_none_or(|v| v.len() >= 4096)
        {
            return Err(anyhow!("Main Notes receipt capacity reached"));
        }
        let previous = state["session_id"].clone();
        let result = change(&mut state)?;
        let session_revision = state
            .as_object_mut()
            .unwrap()
            .remove("_rename_expected_revision");
        state["revision"] = json!(expected
            .checked_add(1)
            .ok_or_else(|| anyhow!("Revision exhausted"))?);
        // The new revision is the next write's expected_revision, so no reread is needed.
        let mut result = result;
        if let Some(fields) = result.as_object_mut() {
            fields.insert("revision".into(), state["revision"].clone());
        }
        state["receipts"][request] = json!({"digest":fingerprint,"result":result});
        if serde_json::to_vec(&state)?.len() > 3 * 1024 * 1024 {
            return Err(anyhow!("Main Notes capacity reached"));
        }
        if !extra.is_empty() || session_revision.is_some() && !previous.is_null() {
            let pending = json!({"request":request,"state":state,"extra":extra,"previous_session":if session_revision.is_some(){previous}else{Value::Null},"expected_session_revision":session_revision});
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
                .bind(&keys.pending)
                .bind(self.seal(&pending)?)
                .execute(&mut *tx)
                .await?;
        } else {
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value").bind(&keys.state).bind(self.seal(&state)?).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Box::pin(self.reconcile_main_chat()).await?;
        Ok(result)
    }
    /// The agents whose Main Notes this user has: the ones they own and the ones they opened
    /// a Main Chat with (`main_chat_users`).
    async fn main_chat_agent_ids(&self) -> Result<Vec<String>> {
        main_chat_users_schema(&self.app_pool).await?;
        Ok(sqlx::query_scalar(
            "SELECT id FROM agent_directory WHERE owner_id=?1
             UNION SELECT agent_id FROM main_chat_users WHERE user_id=?1 ORDER BY 1",
        )
        .bind(&self.user_id)
        .fetch_all(&self.app_pool)
        .await?)
    }
    async fn main_chat_state(&self) -> Result<Value> {
        // Statement reduction S2 item 7: the pending-journal marker, the state and the notes
        // high-water mark in one statement (one committed snapshot) instead of three or four.
        // When no journal is pending and no notes wait to be emitted, that snapshot is the
        // answer; otherwise recovery and emission run exactly as before.
        let keys = self.notes_keys().await?;
        let (pending, state, emitted): (i64, Option<Vec<u8>>, Option<Vec<u8>>) = sqlx::query_as(
            "SELECT EXISTS(SELECT 1 FROM docs WHERE key=?1),
                (SELECT value FROM docs WHERE key=?2),
                (SELECT value FROM docs WHERE key=?3)",
        )
        .bind(&keys.pending)
        .bind(&keys.state)
        .bind(&keys.emitted)
        .fetch_one(&self.agent_pool)
        .await?;
        if pending == 0 {
            let state = state.map(|raw| self.unseal(&raw)).transpose()?;
            let quiet = match &state {
                None => true,
                Some(state) => {
                    let through = emitted
                        .map(|raw| self.unseal(&raw))
                        .transpose()?
                        .and_then(|value| value.as_u64())
                        .unwrap_or(0);
                    state["notes_version"].as_u64().unwrap_or(0) <= through
                }
            };
            if quiet {
                let mut state = state.unwrap_or_else(webagent_chat::main_chat::empty);
                state["agent_id"] = json!(self.agent_id);
                self.agent_settings_into(&keys, &mut state).await?;
                return Ok(state);
            }
        }
        Box::pin(self.reconcile_main_chat()).await?;
        let mut state = self
            .main_chat_raw(&keys.state)
            .await?
            .unwrap_or_else(webagent_chat::main_chat::empty);
        state["agent_id"] = json!(self.agent_id);
        self.agent_settings_into(&keys, &mut state).await?;
        Ok(state)
    }
}

#[cfg(test)]
mod transition_tests {
    use super::*;
    #[tokio::test]
    async fn interrupted_agent_transition_replays_exact_owner_receipt() {
        let (root, app) = crate::runtime_tests::fixture().await;
        let store = app.store.clone();
        let mut state = webagent_chat::main_chat::empty();
        state["revision"] = json!(1);
        state["settings"]["enabled"] = json!(true);
        state["session_id"] = json!("recovered");
        let pending = json!({"request":"recover-once","state":state,"previous_session":null,"expected_session_revision":null,
            "extra":[["session:recovered",{"id":"recovered","agent_id":"shared_default","title":"Main Chat","main_chat":true,"main_chat_agent_id":"shared_default"}]]});
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
            .bind(PENDING)
            .bind(store.seal(&pending).unwrap())
            .execute(&store.agent_pool)
            .await
            .unwrap();
        let restored = Store::open(root.path()).await.unwrap();
        assert_eq!(
            restored.main_chat_state().await.unwrap()["session_id"],
            "recovered"
        );
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM docs WHERE key='session:recovered'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(count, 1);
        // Simulate the earlier durable journal surviving a crash after owner commit.
        sqlx::query("DELETE FROM docs WHERE key=?")
            .bind(KEY)
            .execute(&store.agent_pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
            .bind(PENDING)
            .bind(store.seal(&pending).unwrap())
            .execute(&store.agent_pool)
            .await
            .unwrap();
        assert_eq!(
            restored.main_chat_state().await.unwrap()["session_id"],
            "recovered"
        );
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM docs WHERE key='session:recovered'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(count, 1);
    }
}
