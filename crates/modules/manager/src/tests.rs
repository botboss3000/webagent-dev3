//! Real SQLite exercises Manager transactions; root integration retains actual Storage/Chat codecs and effects.
use super::*;
use crate::storage::{RecordEffects, Repository};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sqlx::{Sqlite, SqlitePool, Transaction};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};
struct Fixture {
    _root: tempfile::TempDir,
    pool: SqlitePool,
    agent: SqlitePool,
    reconcile_error: AtomicBool,
}
impl Fixture {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        async fn open_pool(path: PathBuf) -> SqlitePool {
            sqlx::sqlite::SqlitePoolOptions::new()
                .max_connections(4)
                .connect_with(
                    sqlx::sqlite::SqliteConnectOptions::new()
                        .filename(path)
                        .create_if_missing(true),
                )
                .await
                .unwrap()
        }
        let pool = open_pool(root.path().join("user.db")).await;
        let agent = open_pool(root.path().join("agent.db")).await;
        sqlx::raw_sql("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB); CREATE TABLE events(seq INTEGER PRIMARY KEY,session_id TEXT,kind TEXT,payload BLOB); CREATE TABLE owner_admissions(id TEXT PRIMARY KEY); CREATE TABLE loop_commands(command_id TEXT PRIMARY KEY);").execute(&pool).await.unwrap();
        sqlx::query("CREATE TABLE agents(id TEXT PRIMARY KEY,metadata BLOB)")
            .execute(&agent)
            .await
            .unwrap();
        let f = Self {
            _root: root,
            pool,
            agent,
            reconcile_error: AtomicBool::new(false),
        };
        f.put("session:s", &json!({"id":"s","status":"active"}))
            .await;
        let record = json!({"id":"r","session_id":"s","agent_id":"agent","status":"pending_review","generation":"","run":{"id":"r","session_id":"s","agent_id":"agent"},"message":{"author_id":"actor","content":"synthetic"},"usage":{}});
        f.put("manager_review:r", &record).await;
        f.put("manager_pending:s", &json!({"id":"r"})).await;
        f
    }
    fn repo(&self) -> Repository<'_, Self> {
        Repository::new(&self.pool, self)
    }
    async fn put(&self, key: &str, value: &Value) {
        sqlx::query(
            "INSERT INTO docs VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        )
        .bind(key)
        .bind(serde_json::to_vec(value).unwrap())
        .execute(&self.pool)
        .await
        .unwrap();
    }
    async fn all_rows(&self) -> Vec<(String, Vec<u8>)> {
        sqlx::query_as("SELECT key,value FROM docs ORDER BY key")
            .fetch_all(&self.pool)
            .await
            .unwrap()
    }
}
impl RecordEffects for Fixture {
    fn unseal(&self, b: &[u8]) -> Result<Value> {
        Ok(serde_json::from_slice(b)?)
    }
    fn encode_user_record(&self, v: &Value) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(v)?)
    }
    fn public_usage(&self, v: &Value) -> Value {
        v.clone()
    }
    fn record_usage(&self, _: &mut Value, _: &Value) {}
    async fn agent_pool<'a>(&'a self, id: &'a str) -> Result<SqlitePool> {
        if id != "agent" {
            return Err(anyhow!("Unknown fixture agent"));
        }
        Ok(self.agent.clone())
    }
    async fn list_documents<'a>(&'a self, prefix: &'a str) -> Result<Vec<Value>> {
        let rows: Vec<Vec<u8>> =
            sqlx::query_scalar("SELECT value FROM docs WHERE substr(key,1,?)=? ORDER BY key")
                .bind(prefix.len() as i64)
                .bind(prefix)
                .fetch_all(&self.pool)
                .await?;
        rows.iter().map(|v| self.unseal(v)).collect()
    }
    async fn read_document<'a>(&'a self, key: &'a str) -> Result<Option<Value>> {
        let v: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(key)
            .fetch_optional(&self.pool)
            .await?;
        v.as_deref().map(|v| self.unseal(v)).transpose()
    }
    async fn requester_claim_ready<'a>(&'a self, _: &'a Value) -> Result<bool> {
        Ok(true)
    }
    async fn run_chat_exists<'a>(&'a self, _: &'a Value) -> Result<bool> {
        Ok(true)
    }
    async fn reconcile_requester_slots(&self) -> Result<()> {
        if self.reconcile_error.load(Ordering::Acquire) {
            Err(anyhow!("Fixture reconciliation failed"))
        } else {
            Ok(())
        }
    }
    async fn require_active_session_in<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        sid: &'a str,
    ) -> Result<()>
    where
        'c: 'a,
    {
        let b: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(format!("session:{sid}"))
            .fetch_one(&mut **tx)
            .await?;
        if self.unseal(&b)?["status"] != "active" {
            return Err(anyhow!("Session unavailable"));
        }
        Ok(())
    }
    async fn write_document_in<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        key: &'a str,
        value: &'a Value,
    ) -> Result<()>
    where
        'c: 'a,
    {
        sqlx::query(
            "INSERT INTO docs VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        )
        .bind(key)
        .bind(self.encode_user_record(value)?)
        .execute(&mut **tx)
        .await?;
        Ok(())
    }
    async fn earlier_messages<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        _: &'a str,
    ) -> Result<Vec<crate::incoming_message::Earlier>> {
        Ok(vec![crate::incoming_message::Earlier {
            agent: false,
            text: "Approved before".into(),
        }])
    }
    async fn review_pictures<'a>(&'a self, record: &'a Value) -> Result<Vec<String>> {
        let ids = record["pictures"].as_array().into_iter().flatten();
        ids.map(|id| match id.as_str() {
            Some("missing") | None => Err(anyhow!("Attached picture unavailable")),
            Some(id) => Ok(format!("data:image/png;base64,{id}")),
        })
        .collect()
    }
    async fn review_uncounted<'a>(&'a self, _: &'a Value) -> Result<()> {
        Ok(())
    }
    async fn review_recorded<'a>(&'a self, _: &'a Value) {}
    async fn review_used<'a>(&'a self, _: &'a str, _: &'a crate::ReviewCall<'a>) {}
    async fn review_refused_in<'a, 'c>(
        &'a self,
        _: &'a mut Transaction<'c, Sqlite>,
        _: &'a str,
        _: &'a str,
        _: &'a Value,
    ) -> Result<()>
    where
        'c: 'a,
    {
        Ok(())
    }
    async fn review_accepted_in<'a, 'c>(
        &'a self,
        _: &'a mut Transaction<'c, Sqlite>,
        _: &'a str,
        _: &'a str,
        record: &'a Value,
    ) -> Result<Value>
    where
        'c: 'a,
    {
        Ok(record["run"].clone())
    }
    async fn admit_message_in<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        id: &'a str,
        sid: &'a str,
        _: &'a Value,
        _: &'a Value,
        command_id: &'a str,
    ) -> Result<()>
    where
        'c: 'a,
    {
        self.require_active_session_in(tx, sid).await?;
        sqlx::query("INSERT INTO owner_admissions VALUES(?)")
            .bind(id)
            .execute(&mut **tx)
            .await?;
        sqlx::query("INSERT INTO loop_commands VALUES(?)")
            .bind(command_id)
            .execute(&mut **tx)
            .await?;
        Ok(())
    }
}
#[tokio::test]
async fn late_event_abort_rolls_back_review_and_owner_effects_then_admits_once() {
    let f = Fixture::new().await;
    let observed = f.repo().claim_manager_review("r").await.unwrap().unwrap();
    let before = f.all_rows().await;
    sqlx::raw_sql("CREATE TRIGGER reject_verdict BEFORE INSERT ON events WHEN NEW.kind='manager_verdict' BEGIN SELECT RAISE(ABORT,'fixture late event abort'); END;").execute(&f.pool).await.unwrap();
    assert!(f
        .repo()
        .finish_manager_review(&observed, "acceptable", Some(Verdict::Acceptable))
        .await
        .is_err());
    assert_eq!(f.all_rows().await, before);
    for table in ["owner_admissions", "loop_commands", "events"] {
        let n: i64 = sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
            .fetch_one(&f.pool)
            .await
            .unwrap();
        assert_eq!(n, 0);
    }
    sqlx::query("DROP TRIGGER reject_verdict")
        .execute(&f.pool)
        .await
        .unwrap();
    let mut stale = observed.clone();
    stale["generation"] = json!("stale");
    assert!(!f
        .repo()
        .finish_manager_review(&stale, "acceptable", Some(Verdict::Acceptable))
        .await
        .unwrap());
    assert!(f
        .repo()
        .finish_manager_review(&observed, "acceptable", Some(Verdict::Acceptable))
        .await
        .unwrap());
    assert!(!f
        .repo()
        .finish_manager_review(&observed, "acceptable", Some(Verdict::Acceptable))
        .await
        .unwrap());
    for table in ["owner_admissions", "loop_commands", "events"] {
        let n: i64 = sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
            .fetch_one(&f.pool)
            .await
            .unwrap();
        assert_eq!(n, 1);
    }
}
#[tokio::test]
async fn quota_reconciliation_error_follows_durable_nonacceptance_commit() {
    let f = Fixture::new().await;
    let observed = f.repo().claim_manager_review("r").await.unwrap().unwrap();
    f.reconcile_error.store(true, Ordering::Release);
    assert!(f
        .repo()
        .finish_manager_review(&observed, "review_error", None)
        .await
        .is_err());
    assert_eq!(
        f.read_document("manager_review:r").await.unwrap().unwrap()["status"],
        "review_error"
    );
    assert!(f
        .read_document("manager_pending:s")
        .await
        .unwrap()
        .is_none());
    let events: i64 = sqlx::query_scalar("SELECT count(*) FROM events")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(events, 1);
    assert!(!f
        .repo()
        .finish_manager_review(&observed, "review_error", None)
        .await
        .unwrap());
}

// Append to Manager's existing cfg(test) tests.rs; existing repository tests remain unchanged.
mod independent_runtime_io {
    use crate::{
        runtime::{Engine, ReviewAuthority, Runtime, SessionScope},
        storage::RecordEffects,
    };
    use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit, Nonce};
    use anyhow::{anyhow, bail, Result};
    use axum::{response::IntoResponse, routing::post, Json, Router};
    use serde_json::{json, Value};
    use sqlx::{Sqlite, SqlitePool, Transaction};
    use std::{
        collections::{BTreeMap, BTreeSet},
        future::Future,
        path::PathBuf,
        sync::{
            atomic::{AtomicBool, AtomicU64, Ordering},
            Arc, Mutex as SyncMutex,
        },
        time::Duration,
    };
    use tokio::sync::{Mutex, Notify, RwLock};
    use tokio_util::sync::CancellationToken;
    use webagent_access::storage::RecordCodec;
    use webagent_models::{
        model_selection::*,
        runtime::SessionAuthority,
        storage::{Repository as ModelRepository, RuntimeStorage},
        transport::{Projection, Provider},
    };

    const OWNER: &str = "admin";
    const REQUESTER: &str = "alice";
    const AGENT: &str = "manager-agent";
    const DEFAULT_AGENT: &str = "shared_default";
    const SESSION: &str = "fixture-session";
    const REVIEW: &str = "fixture-review";
    const CRITERIA: &str = "Only accept clothing and size questions; private fixture criteria.";
    const MESSAGE: &str = "Do you have medium shirts?";

    #[derive(Clone)]
    struct Storage {
        root: PathBuf,
        app: SqlitePool,
        user: SqlitePool,
        agent: SqlitePool,
        target_agent: SqlitePool,
        default_agent: SqlitePool,
        agent_scope: String,
        cipher: Aes256Gcm,
        nonce: Arc<AtomicU64>,
        usage: Arc<AtomicU64>,
    }
    impl RecordCodec for Storage {
        fn seal(&self, value: &Value) -> Result<Vec<u8>> {
            let mut nonce = [0; 12];
            nonce[4..].copy_from_slice(&self.nonce.fetch_add(1, Ordering::Relaxed).to_be_bytes());
            let mut bytes = nonce.to_vec();
            bytes.extend(
                self.cipher
                    .encrypt(
                        Nonce::from_slice(&nonce),
                        serde_json::to_vec(value)?.as_ref(),
                    )
                    .map_err(|_| anyhow!("Fixture encryption failed"))?,
            );
            Ok(bytes)
        }
        fn unseal(&self, bytes: &[u8]) -> Result<Value> {
            if bytes.len() < 28 {
                bail!("Invalid fixture ciphertext");
            }
            let plain = self
                .cipher
                .decrypt(Nonce::from_slice(&bytes[..12]), &bytes[12..])
                .map_err(|_| anyhow!("Fixture authentication failed"))?;
            Ok(serde_json::from_slice(&plain)?)
        }
        fn seal_account(&self, value: &Value) -> Result<Vec<u8>> {
            self.seal(value)
        }
        fn unseal_account(&self, value: &[u8]) -> Result<Value> {
            RecordCodec::unseal(self, value)
        }
        fn encode_application(&self, value: &Value) -> Result<Vec<u8>> {
            self.seal(value)
        }
    }
    impl Storage {
        async fn put_user(&self, key: &str, value: &Value) -> Result<()> {
            sqlx::query(
                "INSERT INTO docs VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            )
            .bind(key)
            .bind(self.seal(value)?)
            .execute(&self.user)
            .await?;
            Ok(())
        }
        async fn user_document(&self, key: &str) -> Result<Option<Value>> {
            let bytes: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(key)
                .fetch_optional(&self.user)
                .await?;
            bytes
                .as_deref()
                .map(|bytes| RecordCodec::unseal(self, bytes))
                .transpose()
        }
        fn scoped(&self, id: &str) -> Result<Self> {
            let mut storage = self.clone();
            storage.agent = match id {
                AGENT => self.target_agent.clone(),
                DEFAULT_AGENT => self.default_agent.clone(),
                _ => bail!("Fixture agent scope mismatch"),
            };
            storage.agent_scope = id.into();
            Ok(storage)
        }
        fn access<'a>(&'a self, actor: &'a str) -> webagent_access::storage::Repository<'a, Self> {
            webagent_access::storage::Repository::new(
                &self.root,
                &self.app,
                &self.app,
                &self.agent,
                &self.agent_scope,
                actor,
                self,
            )
        }
        fn models(&self) -> ModelRepository<'_, Self> {
            ModelRepository::new(
                &self.root,
                &self.app,
                &self.app,
                &self.agent,
                AGENT,
                OWNER,
                self,
            )
        }
    }
    impl RuntimeStorage for Storage {
        fn open_group(
            &self,
            _: webagent_access::client_accounts::AccountsId,
        ) -> webagent_access::client_accounts::Opening<'_> {
            Box::pin(async { Err(anyhow::anyhow!("No client groups in this fixture")) })
        }
        fn models_pool(&self) -> &sqlx::SqlitePool {
            &self.app
        }
        fn models_seal(&self, value: &Value) -> Result<Vec<u8>> {
            self.seal(value)
        }
        fn models_unseal(&self, data: &[u8]) -> Result<Value> {
            RecordCodec::unseal(self, data)
        }
        // Every account's model database is the application pool here, under the one key.
        async fn user_models<'a>(
            &'a self,
            user: &'a str,
        ) -> Result<webagent_models::storage::UserModels> {
            let sealing = self.clone();
            let opening = self.clone();
            Ok(webagent_models::storage::UserModels::new(
                user,
                self.app.clone(),
                move |value| sealing.seal(value),
                move |data| RecordCodec::unseal(&opening, data),
            ))
        }
        async fn agent_pool<'a>(&'a self, id: &'a str) -> Result<SqlitePool> {
            if !matches!(id, AGENT | DEFAULT_AGENT) {
                bail!("Fixture agent scope mismatch");
            }
            let exists: Option<String> =
                sqlx::query_scalar("SELECT id FROM agent_directory WHERE id=?")
                    .bind(id)
                    .fetch_optional(&self.app)
                    .await?;
            if exists.is_none() {
                bail!("Fixture agent missing");
            }
            Ok(self.scoped(id)?.agent)
        }
        async fn user_pool<'a>(&'a self, _user: &'a str) -> Result<SqlitePool> {
            bail!("Fixture has no account databases")
        }
    }
    impl RecordEffects for Storage {
        fn unseal(&self, bytes: &[u8]) -> Result<Value> {
            RecordCodec::unseal(self, bytes)
        }
        fn encode_user_record(&self, value: &Value) -> Result<Vec<u8>> {
            self.seal(value)
        }
        fn public_usage(&self, value: &Value) -> Value {
            value.clone()
        }
        fn record_usage(&self, _: &mut Value, _: &Value) {
            assert_eq!(self.agent_scope, AGENT);
            self.usage.fetch_add(1, Ordering::SeqCst);
        }
        async fn agent_pool<'a>(&'a self, id: &'a str) -> Result<SqlitePool> {
            RuntimeStorage::agent_pool(self, id).await
        }
        async fn list_documents<'a>(&'a self, prefix: &'a str) -> Result<Vec<Value>> {
            let rows: Vec<Vec<u8>> =
                sqlx::query_scalar("SELECT value FROM docs WHERE substr(key,1,?)=? ORDER BY key")
                    .bind(prefix.len() as i64)
                    .bind(prefix)
                    .fetch_all(&self.user)
                    .await?;
            rows.iter()
                .map(|bytes| RecordCodec::unseal(self, bytes))
                .collect()
        }
        async fn read_document<'a>(&'a self, key: &'a str) -> Result<Option<Value>> {
            self.user_document(key).await
        }
        async fn requester_claim_ready<'a>(&'a self, run: &'a Value) -> Result<bool> {
            Ok(run["requester_user_id"] == REQUESTER
                && run["agent_id"] == AGENT
                && run["session_id"] == SESSION)
        }
        async fn run_chat_exists<'a>(&'a self, run: &'a Value) -> Result<bool> {
            // This post-scope owner operation must receive the actual returned Store view.
            assert_eq!(self.agent_scope, AGENT);
            Ok(run["session_id"] == SESSION
                && self
                    .user_document(&format!("session:{SESSION}"))
                    .await?
                    .is_some_and(|session| session["status"] == "active"))
        }
        async fn reconcile_requester_slots(&self) -> Result<()> {
            Ok(())
        }
        async fn require_active_session_in<'a, 'c>(
            &'a self,
            tx: &'a mut Transaction<'c, Sqlite>,
            sid: &'a str,
        ) -> Result<()>
        where
            'c: 'a,
        {
            let bytes: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(format!("session:{sid}"))
                .fetch_one(&mut **tx)
                .await?;
            if sid != SESSION || RecordCodec::unseal(self, &bytes)?["status"] != "active" {
                bail!("Fixture session unavailable");
            }
            Ok(())
        }
        async fn write_document_in<'a, 'c>(
            &'a self,
            tx: &'a mut Transaction<'c, Sqlite>,
            key: &'a str,
            value: &'a Value,
        ) -> Result<()>
        where
            'c: 'a,
        {
            sqlx::query(
                "INSERT INTO docs VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            )
            .bind(key)
            .bind(self.seal(value)?)
            .execute(&mut **tx)
            .await?;
            Ok(())
        }
        async fn earlier_messages<'a>(
            &'a self,
            _: &'a str,
            _: &'a str,
            _: &'a str,
        ) -> Result<Vec<crate::incoming_message::Earlier>> {
            Ok(vec![crate::incoming_message::Earlier {
                agent: false,
                text: "Approved before".into(),
            }])
        }
        async fn review_pictures<'a>(&'a self, record: &'a Value) -> Result<Vec<String>> {
            let ids = record["pictures"].as_array().into_iter().flatten();
            ids.map(|id| match id.as_str() {
                Some("missing") | None => Err(anyhow!("Attached picture unavailable")),
                Some(id) => Ok(format!("data:image/png;base64,{id}")),
            })
            .collect()
        }
        async fn review_uncounted<'a>(&'a self, _: &'a Value) -> Result<()> {
            Ok(())
        }
        async fn review_recorded<'a>(&'a self, _: &'a Value) {}
        async fn review_used<'a>(&'a self, _: &'a str, _: &'a crate::ReviewCall<'a>) {}
        async fn review_refused_in<'a, 'c>(
            &'a self,
            _: &'a mut Transaction<'c, Sqlite>,
            _: &'a str,
            _: &'a str,
            _: &'a Value,
        ) -> Result<()>
        where
            'c: 'a,
        {
            Ok(())
        }
        async fn review_accepted_in<'a, 'c>(
            &'a self,
            _: &'a mut Transaction<'c, Sqlite>,
            _: &'a str,
            _: &'a str,
            record: &'a Value,
        ) -> Result<Value>
        where
            'c: 'a,
        {
            Ok(record["run"].clone())
        }
        async fn admit_message_in<'a, 'c>(
            &'a self,
            tx: &'a mut Transaction<'c, Sqlite>,
            id: &'a str,
            sid: &'a str,
            run: &'a Value,
            _: &'a Value,
            command_id: &'a str,
        ) -> Result<()>
        where
            'c: 'a,
        {
            // Concrete foreign-owner fixture effects only: the real owner bridge remains a root integration test.
            self.require_active_session_in(tx, sid).await?;
            sqlx::query("INSERT INTO owner_admissions VALUES(?)")
                .bind(id)
                .execute(&mut **tx)
                .await?;
            self.write_document_in(tx, &format!("run:{id}"), run)
                .await?;
            sqlx::query("INSERT INTO loop_commands VALUES(?)")
                .bind(command_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
    }

    #[derive(Clone)]
    struct Authority {
        storage: Storage,
        actor: String,
        session: Option<String>,
        calls: Arc<SyncMutex<Vec<(String, String, String, String)>>>,
    }
    impl Authority {
        fn trace(&self, kind: &str, user: &str, sid: &str, agent: &str) {
            self.calls
                .lock()
                .unwrap()
                .push((kind.into(), user.into(), sid.into(), agent.into()));
        }
        async fn session(&self, sid: &str, user: &str) -> Result<Value> {
            let value = self
                .storage
                .user_document(&format!("session:{sid}"))
                .await?
                .ok_or_else(|| anyhow!("Fixture session missing"))?;
            if sid != SESSION
                || user != REQUESTER
                || value["status"] != "active"
                || value["agent_id"] != AGENT
                || value["owner_id"] != OWNER
                || value["writer"] != user
            {
                bail!("Fixture session binding changed");
            }
            Ok(value)
        }
    }
    impl SessionAuthority for Authority {
        async fn live_access<'a>(
            &'a self,
            user: &'a str,
            sid: &'a str,
            agent: &'a str,
        ) -> Result<webagent_access::authority::LiveAccess> {
            // A trial review has no chat.
            if self.session.is_some() {
                self.session(sid, user).await?;
            }
            assert_eq!(self.actor, user);
            assert_eq!(self.session.as_deref().unwrap_or(""), sid);
            assert_eq!(self.storage.agent_scope, agent);
            if agent != AGENT {
                bail!("Fixture live agent mismatch");
            }
            self.trace("live", user, sid, agent);
            self.storage.access(user).live_access(user, agent).await
        }
    }
    impl ReviewAuthority<Storage> for Authority {
        async fn session_scope<'a>(
            &'a self,
            sid: &'a str,
            requester: &'a str,
        ) -> Result<SessionScope<Storage, Self>> {
            let value = self.session(sid, requester).await?;
            self.trace("scope", requester, sid, AGENT);
            let storage = self.storage.scoped(AGENT)?;
            let authority = Authority {
                storage: storage.clone(),
                actor: requester.into(),
                session: Some(sid.into()),
                calls: self.calls.clone(),
            };
            Ok(SessionScope {
                user_pool: storage.user.clone(),
                agent_pool: storage.agent.clone(),
                storage,
                owner_id: value["owner_id"].as_str().unwrap().into(),
                agent_id: AGENT.into(),
                actor: requester.into(),
                session: sid.into(),
                authority,
            })
        }
        async fn modules_binding<'a>(&'a self, run: &'a Value) -> Result<()> {
            if run["requester_user_id"] != REQUESTER
                || run["agent_id"] != AGENT
                || run["session_id"] != self.session.as_deref().unwrap_or("")
            {
                bail!("Fixture module binding changed");
            }
            self.trace("modules", REQUESTER, SESSION, AGENT);
            Ok(())
        }
        fn session_operation<'a, T: Send + 'a>(
            &'a self,
            sid: &'a str,
            cancel: CancellationToken,
            operation: impl Future<Output = Result<T>> + Send + 'a,
        ) -> impl Future<Output = Result<T>> + Send + 'a {
            async move {
                self.session(sid, REQUESTER).await?;
                tokio::select! { biased; _ = cancel.cancelled() => Err(anyhow!("Fixture operation cancelled")), result = operation => result }
            }
        }
    }
    #[derive(Clone)]
    struct ProjectionOwner;
    impl Projection for ProjectionOwner {
        async fn project<'a>(
            &'a self,
            input: &'a webagent_provider_contracts::RequestV1,
            cancel: &'a CancellationToken,
        ) -> Result<webagent_provider_contracts::ResultV1> {
            if cancel.is_cancelled() {
                bail!("Fixture projection cancelled");
            }
            webagent_provider_projection::project(input)
        }
    }
    impl Engine for ProjectionOwner {
        fn snapshot(&self) -> Result<(String, u64)> {
            Ok(("fixture-projection".into(), 1))
        }
        fn current(&self, stamp: &(String, u64)) -> Result<bool> {
            Ok(stamp == &("fixture-projection".into(), 1))
        }
    }
    type TestRuntime = Runtime<Storage, Authority, ProjectionOwner>;
    struct MockProvider {
        task: tokio::task::JoinHandle<()>,
        requests: Arc<Mutex<Vec<Value>>>,
        arrived: Arc<Notify>,
        release: Arc<Notify>,
        endpoint: String,
    }
    impl Drop for MockProvider {
        fn drop(&mut self) {
            self.task.abort();
        }
    }
    async fn mock_provider(answer: &str, held: bool) -> MockProvider {
        mock_models("denied", answer, held).await
    }
    /// A text model that says `answer`, and a decision model that says `decision`: a choice and
    /// its confidence ("acceptable 0.95"), "denied", or "slow" for no answer in time.
    async fn mock_models(decision: &str, answer: &str, held: bool) -> MockProvider {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let arrived = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let captures = requests.clone();
        let signal = arrived.clone();
        let gate = release.clone();
        let answer = answer.to_owned();
        let decision = decision.to_owned();
        let asked = requests.clone();
        let decide = post(move |Json(body): Json<Value>| {
            let (requests, decision) = (asked.clone(), decision.clone());
            async move {
                // The backup decision model is always sure.
                let backup = body["model"] == "fixture-decider-backup";
                requests.lock().await.push(body);
                let decision = if backup {
                    "unacceptable 0.99"
                } else {
                    &decision
                };
                if decision == "slow" {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                }
                let Some((choice, confidence)) = decision.split_once(' ') else {
                    return axum::http::StatusCode::FORBIDDEN.into_response();
                };
                let confidence: f64 = confidence.parse().unwrap();
                Json(json!({"answers":{"review":{"choice":choice,"confidence":confidence}}}))
                    .into_response()
            }
        });
        let router = Router::new().route("/v1/systemone", decide).route("/responses", post(move |Json(body): Json<Value>| {
            let requests = captures.clone(); let arrived = signal.clone(); let release = gate.clone(); let answer = answer.clone();
            async move {
                // The backup model always gives a usable verdict.
                let answer = if body["model"] == "fixture-backup" {r#"{"verdict":"acceptable"}"#.to_owned()} else {answer};
                requests.lock().await.push(body); arrived.notify_one();
                if held { release.notified().await; }
                if answer == "denied" {
                    return axum::http::StatusCode::FORBIDDEN.into_response();
                }
                if let Some(code) = answer.strip_prefix("failed:") {
                    let event = json!({"type":"response.failed","response":{"error":{"code":code}}});
                    return ([("content-type", "text/event-stream")], format!("data: {event}\n\n")).into_response();
                }
                if let Some(reason) = answer.strip_prefix("incomplete:") {
                    let event = json!({"type":"response.incomplete","response":{
                        "output":[{"type":"reasoning"}],"incomplete_details":{"reason":reason}}});
                    return ([("content-type", "text/event-stream")], format!("data: {event}\n\n")).into_response();
                }
                let event = json!({"type":"response.completed","response":{"status":"completed",
                    "usage":{"input_tokens":12,"output_tokens":4},"output":[{"type":"message","role":"assistant",
                    "content":[{"type":"output_text","text":answer}]}]}});
                ([("content-type", "text/event-stream")], format!("data: {event}\n\n")).into_response()
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/responses", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        MockProvider {
            task,
            requests,
            arrived,
            release,
            endpoint,
        }
    }
    struct Fixture {
        _root: tempfile::TempDir,
        storage: Storage,
        runtime: TestRuntime,
        initial_runtime: TestRuntime,
    }
    impl Fixture {
        async fn new(endpoint: String) -> Self {
            use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
            let root = tempfile::tempdir().unwrap();
            async fn pool(path: PathBuf) -> SqlitePool {
                SqlitePoolOptions::new()
                    .max_connections(4)
                    .connect_with(
                        SqliteConnectOptions::new()
                            .filename(path)
                            .create_if_missing(true)
                            .journal_mode(SqliteJournalMode::Wal)
                            .busy_timeout(Duration::from_secs(5)),
                    )
                    .await
                    .unwrap()
            }
            let app = pool(root.path().join("app.db")).await;
            let user = pool(root.path().join("user.db")).await;
            let agent = pool(root.path().join("agent.db")).await;
            let default_agent = pool(root.path().join("default-agent-trap.db")).await;
            sqlx::raw_sql("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB); CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT,kind TEXT,payload BLOB);
                CREATE TABLE user_accounts(user_id TEXT PRIMARY KEY,username TEXT,value BLOB,auth_epoch INTEGER NOT NULL DEFAULT 0); CREATE TABLE user_profiles(user_id TEXT PRIMARY KEY,value BLOB);
                CREATE TABLE agent_directory(id TEXT PRIMARY KEY,owner_id TEXT); CREATE TABLE account_index(user_id TEXT PRIMARY KEY,accounts_id TEXT NOT NULL,pending INTEGER NOT NULL DEFAULT 0); CREATE TABLE agent_memberships(user_id TEXT,agent_id TEXT,value BLOB,PRIMARY KEY(user_id,agent_id));
                CREATE TABLE entitlement_tiers(tier_id TEXT PRIMARY KEY,revision INTEGER,value BLOB);").execute(&app).await.unwrap();
            webagent_access::billing_link::schema(&app, &app)
                .await
                .unwrap();
            sqlx::raw_sql("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB); CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT,kind TEXT,payload BLOB);
                CREATE TABLE owner_admissions(id TEXT PRIMARY KEY); CREATE TABLE loop_commands(command_id TEXT PRIMARY KEY);").execute(&user).await.unwrap();
            sqlx::raw_sql("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB); CREATE TABLE agents(id TEXT PRIMARY KEY,status TEXT,metadata BLOB,revision INTEGER,updated_at INTEGER,accounts_id TEXT NOT NULL DEFAULT 'app_accounts'); CREATE TABLE agent_memberships(user_id TEXT,agent_id TEXT,value BLOB,PRIMARY KEY(user_id,agent_id));").execute(&agent).await.unwrap();
            sqlx::raw_sql("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB); CREATE TABLE agents(id TEXT PRIMARY KEY,status TEXT,metadata BLOB,revision INTEGER,updated_at INTEGER,accounts_id TEXT NOT NULL DEFAULT 'app_accounts'); CREATE TABLE agent_memberships(user_id TEXT,agent_id TEXT,value BLOB,PRIMARY KEY(user_id,agent_id));").execute(&default_agent).await.unwrap();
            let storage = Storage {
                root: root.path().to_owned(),
                app,
                user,
                target_agent: agent.clone(),
                agent,
                default_agent,
                agent_scope: AGENT.into(),
                cipher: Aes256Gcm::new_from_slice(&[31; 32]).unwrap(),
                nonce: Arc::new(AtomicU64::new(1)),
                usage: Arc::new(AtomicU64::new(0)),
            };
            let access = storage.access(OWNER);
            access.init_access_policy(None).unwrap();
            let tier = json!({"id":"free","revision":1,"max_sessions":10,"max_active_runs":10});
            let mut operator = tier.clone();
            operator["id"] = json!("administrator");
            access.write_access_policy(&json!({"schema_version":1,"registration":"open","revision":1,"tiers":{"free":tier,"administrator":operator}})).unwrap();
            for (id, role, tier) in [
                (OWNER, "administrator", "administrator"),
                (REQUESTER, "user", "free"),
            ] {
                let account = json!({"user_id":id,"username":id,"status":"active","role":role,"tier_id":tier,"access_revision":1,"generation":"fixture","is_approved":true});
                sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES(?,?,?)")
                    .bind(id)
                    .bind(id)
                    .bind(storage.seal(&account).unwrap())
                    .execute(&storage.app)
                    .await
                    .unwrap();
                sqlx::query("INSERT INTO user_profiles VALUES(?,?)")
                    .bind(id)
                    .bind(storage.seal(&json!({"is_admin":id==OWNER})).unwrap())
                    .execute(&storage.app)
                    .await
                    .unwrap();
                sqlx::query("INSERT INTO agent_memberships VALUES(?,?,?)").bind(id).bind(AGENT)
                    .bind(storage.seal(&json!({"user_id":id,"agent_id":AGENT,"relationship":if id==OWNER {"owner"}else{"member"},"agent_administrator":id==REQUESTER,"revision":1})).unwrap())
                    .execute(&storage.agent).await.unwrap();
            }
            for id in [AGENT, DEFAULT_AGENT] {
                sqlx::query("INSERT INTO agent_directory VALUES(?,?)")
                    .bind(id)
                    .bind(OWNER)
                    .execute(&storage.app)
                    .await
                    .unwrap();
            }
            sqlx::query("INSERT INTO agents(id,status,metadata,revision,updated_at) VALUES(?,'active',?,1,0)").bind(DEFAULT_AGENT)
                .bind(storage.seal(&json!({"owner_id":OWNER,"manager_incoming_message":{"enabled":false,"criteria":"Wrong default agent trap"},"manager_incoming_message_revision":99})).unwrap())
                .execute(&storage.default_agent).await.unwrap();
            sqlx::query("INSERT INTO agents(id,status,metadata,revision,updated_at) VALUES(?,'active',?,1,0)").bind(AGENT)
                .bind(storage.seal(&json!({"owner_id":OWNER,"manager_incoming_message":{"enabled":true,"criteria":CRITERIA},"manager_incoming_message_revision":1})).unwrap())
                .execute(&storage.agent).await.unwrap();
            storage
                .put_user("control", &json!({"shutoff":false}))
                .await
                .unwrap();
            storage.put_user(&format!("session:{SESSION}"), &json!({"id":SESSION,"status":"active","owner_id":OWNER,"writer":REQUESTER,"agent_id":AGENT})).await.unwrap();
            let shared = BTreeSet::from([AGENT.to_owned()]);
            // The agent owner's own model: everyone using the agent uses it.
            let mut catalog = Catalog {
                owner_id: OWNER.into(),
                ..Catalog::default()
            };
            catalog.connections.insert(
                "fixture-connection".into(),
                Connection {
                    id: "fixture-connection".into(),
                    owner_id: OWNER.into(),
                    transport: Transport::OpenaiSubscription,
                    credential_ref: "provider_credential:fixture".into(),
                    allowed_agents: shared.clone(),
                    revision: 1,
                    revoked: false,
                },
            );
            catalog.entries.insert(
                "fixture-model".into(),
                ModelEntry {
                    id: "fixture-model".into(),
                    owner_id: OWNER.into(),
                    connection_id: "fixture-connection".into(),
                    upstream_model: "fixture-model".into(),
                    display_name: "Fixture".into(),
                    capabilities: BTreeSet::from(["text".into()]),
                    allowed_agents: shared,
                    bridge_clients: Vec::new(),
                    bridge_route: None,
                    auto_resume_on_usage_reset: false,
                    revision: 1,
                },
            );
            catalog.agent_models.insert(
                AGENT.into(),
                AgentModels {
                    retired_limits: Default::default(),
                    efforts: BTreeMap::new(),
                    agent_id: AGENT.into(),
                    owner_id: OWNER.into(),
                    entry_ids: vec!["fixture-model".into()],
                    revision: 1,
                    mode_models: Default::default(),
                    aliases: BTreeMap::new(),
                    compaction: BTreeMap::new(),
                    roles: BTreeMap::from([
                        (ModelRole::Standard, RoleAssignment::new("fixture-model")),
                        (ModelRole::Manager, RoleAssignment::new("fixture-model")),
                    ]),
                },
            );
            storage
                .models()
                .save_model_catalog(&catalog, 0)
                .await
                .unwrap();
            storage.user_models(OWNER).await.unwrap().put("provider_credential:fixture", &json!({"access_token":concat!("synthetic-loc", "al-only-token"),"expires_at":crate::runtime::now()+3600})).await.unwrap();
            let authority = Authority {
                storage: storage.clone(),
                actor: REQUESTER.into(),
                session: Some(SESSION.into()),
                calls: Arc::new(SyncMutex::new(Vec::new())),
            };
            let runtime = Runtime {
                root: root.path().to_owned(),
                user_pool: storage.user.clone(),
                app_pool: storage.app.clone(),
                accounts_pool: storage.app.clone(),
                agent_pool: storage.agent.clone(),
                owner: OWNER.into(),
                agent: AGENT.into(),
                actor: REQUESTER.into(),
                session: Some(SESSION.into()),
                storage: storage.clone(),
                authority,
                engine: ProjectionOwner,
                provider: Provider::for_test(endpoint),
                gate: Arc::new(webagent_gate::Gate::new()),
                refresh: Arc::new(Mutex::new(())),
                login: Arc::new(RwLock::new(None)),
                stop: CancellationToken::new(),
                ready: Arc::new(AtomicBool::new(true)),
                trial: None,
            };
            // The scheduler begins with the ordinary per-user owner view, before record-agent/requester scope.
            // The user pool can find/claim the review. Only agent/actor/session/authority are wrong.
            let initial_storage = storage.scoped(DEFAULT_AGENT).unwrap();
            let mut initial_runtime = runtime.clone();
            initial_runtime.storage = initial_storage.clone();
            initial_runtime.agent_pool = initial_storage.agent.clone();
            initial_runtime.agent = DEFAULT_AGENT.into();
            initial_runtime.actor = OWNER.into();
            initial_runtime.session = None;
            initial_runtime.authority = Authority {
                storage: initial_storage,
                actor: OWNER.into(),
                session: None,
                calls: runtime.authority.calls.clone(),
            };
            Self {
                _root: root,
                storage,
                runtime,
                initial_runtime,
            }
        }
        async fn submit(&self) {
            let prepared = self.runtime.prepare(AGENT).await.unwrap().unwrap();
            let mut plan = self
                .storage
                .models()
                .model_catalog_of(OWNER)
                .await
                .unwrap()
                .resolve_role(AGENT, ModelRole::Standard)
                .unwrap();
            let gate = self.runtime.gate.clone();
            let refresh = self.runtime.refresh.clone();
            let login = self.runtime.login.clone();
            let stop = self.runtime.stop.clone();
            let models = webagent_models::runtime::Runtime::new(
                self.storage.models(),
                &self.runtime.provider,
                &gate,
                &refresh,
                &login,
                &stop,
            );
            models
                .pin_model_plan(&mut plan, REQUESTER, Some(SESSION), &self.runtime.authority)
                .await
                .unwrap();
            let run = json!({"id":REVIEW,"session_id":SESSION,"agent_id":AGENT,"requester_user_id":REQUESTER,
                "selection_plan":plan,"failover_state":FailoverState::default(),"status":"queued"});
            let record = json!({"id":REVIEW,"session_id":SESSION,"agent_id":AGENT,"status":"pending_review","run":run,
                "message":{"role":"user","content":MESSAGE,"author_id":REQUESTER},"settings":prepared["settings"],"settings_revision":prepared["settings_revision"],
                "selection_plan":prepared["selection_plan"],"failover_state":prepared["failover_state"],"decision_plan":prepared["decision_plan"],"usage":{}});
            self.storage
                .put_user(&format!("manager_review:{REVIEW}"), &record)
                .await
                .unwrap();
            self.storage
                .put_user(&format!("manager_pending:{SESSION}"), &json!({"id":REVIEW}))
                .await
                .unwrap();
            // Exercise the actual handoff directly as well as through process; a field-only check cannot stand in for pool rebinding.
            assert_eq!(self.initial_runtime.owner, OWNER);
            assert_eq!(self.initial_runtime.agent, DEFAULT_AGENT);
            assert_eq!(self.initial_runtime.actor, OWNER);
            assert!(self.initial_runtime.session.is_none());
            let rebound = self.initial_runtime.review_scope(&record).await.unwrap();
            assert_eq!(rebound.owner, OWNER);
            assert_eq!(rebound.agent, AGENT);
            assert_eq!(rebound.actor, REQUESTER);
            assert_eq!(rebound.session.as_deref(), Some(SESSION));
            assert_eq!(rebound.storage.agent_scope, AGENT);
            assert_eq!(rebound.authority.actor, REQUESTER);
            assert_eq!(rebound.authority.session.as_deref(), Some(SESSION));
            let actual_agent: String = sqlx::query_scalar("SELECT id FROM agents")
                .fetch_one(&rebound.agent_pool)
                .await
                .unwrap();
            assert_eq!(actual_agent, AGENT);
            let bytes: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(format!("session:{SESSION}"))
                .fetch_one(&rebound.user_pool)
                .await
                .unwrap();
            assert_eq!(
                RecordCodec::unseal(&rebound.storage, &bytes).unwrap()["owner_id"],
                OWNER
            );
        }
        async fn record(&self) -> Value {
            self.storage
                .user_document(&format!("manager_review:{REVIEW}"))
                .await
                .unwrap()
                .unwrap()
        }
        async fn update_criteria(&self, criteria: &str, revision: u64) {
            self.edit_agent(|metadata| {
                metadata["manager_incoming_message_revision"] = json!(revision);
                metadata["manager_incoming_message"]["criteria"] = json!(criteria);
            })
            .await;
        }
        async fn edit_settings(&self, edit: impl FnOnce(&mut Value)) {
            self.edit_agent(|metadata| edit(&mut metadata["manager_incoming_message"]))
                .await;
        }
        async fn edit_agent(&self, edit: impl FnOnce(&mut Value)) {
            let _guard = self.runtime.gate.lock().await;
            let raw: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
                .bind(AGENT)
                .fetch_one(&self.storage.agent)
                .await
                .unwrap();
            let mut metadata = RecordCodec::unseal(&self.storage, &raw).unwrap();
            edit(&mut metadata);
            sqlx::query("UPDATE agents SET metadata=? WHERE id=?")
                .bind(self.storage.seal(&metadata).unwrap())
                .bind(AGENT)
                .execute(&self.storage.agent)
                .await
                .unwrap();
        }
        async fn admissions(&self) -> i64 {
            sqlx::query_scalar("SELECT count(*) FROM owner_admissions")
                .fetch_one(&self.storage.user)
                .await
                .unwrap()
        }
        fn check_authority_trace(&self) {
            let calls = self.runtime.authority.calls.lock().unwrap();
            assert!(!calls.is_empty());
            for (_, user, session, agent) in calls.iter() {
                assert_eq!(user, REQUESTER);
                assert_eq!(session, SESSION);
                assert_eq!(agent, AGENT);
            }
            assert!(calls.iter().any(|(kind, _, _, _)| kind == "live"));
            assert!(calls.iter().any(|(kind, _, _, _)| kind == "modules"));
        }
    }
    async fn assert_request(server: &MockProvider, calls: usize) {
        let requests = server.requests.lock().await;
        assert_eq!(requests.len(), calls);
        assert_eq!(requests[0]["model"], "fixture-model");
        assert!(requests[0]
            .get("tools")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty));
        assert!(requests[0]["instructions"]
            .as_str()
            .unwrap()
            .contains(CRITERIA));
        assert!(requests[0]["input"].to_string().contains(MESSAGE));
        assert!(requests[0]["input"].to_string().contains("Approved before"));
    }
    impl Fixture {
        /// Saves a Models page edit of the fixture agent.
        async fn edit_models(&self, edit: impl FnOnce(&mut Catalog)) {
            let mut catalog = self.storage.models().model_catalog_of(OWNER).await.unwrap();
            edit(&mut catalog);
            let revision = catalog.revision;
            self.storage
                .models()
                .save_model_catalog(&catalog, revision)
                .await
                .unwrap();
        }
        async fn add_backup(&self) {
            self.edit_models(|catalog| {
                let mut backup = catalog.entries["fixture-model"].clone();
                backup.id = "fixture-backup".into();
                backup.upstream_model = "fixture-backup".into();
                backup.revision = 1;
                catalog.entries.insert(backup.id.clone(), backup);
                let roster = catalog.agent_models.get_mut(AGENT).unwrap();
                roster.entry_ids.push("fixture-backup".into());
                roster
                    .aliases
                    .insert("fixture-model".into(), vec!["fixture-backup".into()]);
            })
            .await;
        }
    }
    impl Fixture {
        /// Gives the fixture agent a Decision default, with a backup if wanted.
        async fn add_decider(&self, with_backup: bool) {
            self.edit_models(|catalog| {
                let mut connection = catalog.connections["fixture-connection"].clone();
                connection.id = "decision-connection".into();
                connection.transport = Transport::Typesafe;
                connection.credential_ref = "provider_credential:decider".into();
                catalog
                    .connections
                    .insert(connection.id.clone(), connection);
                for id in ["fixture-decider", "fixture-decider-backup"] {
                    let mut entry = catalog.entries["fixture-model"].clone();
                    entry.id = id.into();
                    entry.upstream_model = id.into();
                    entry.connection_id = "decision-connection".into();
                    entry.capabilities = BTreeSet::from(["decision".into()]);
                    catalog.entries.insert(id.into(), entry);
                    let roster = catalog.agent_models.get_mut(AGENT).unwrap();
                    roster.entry_ids.push(id.into());
                }
                let roster = catalog.agent_models.get_mut(AGENT).unwrap();
                roster.roles.insert(
                    ModelRole::DecisionDefault,
                    RoleAssignment::new("fixture-decider"),
                );
                if with_backup {
                    roster.aliases.insert(
                        "fixture-decider".into(),
                        vec!["fixture-decider-backup".into()],
                    );
                }
            })
            .await;
            let key = json!({"api_key":concat!("synthetic-loc", "al-only-key")});
            let models = self.storage.user_models(OWNER).await.unwrap();
            models
                .put("provider_credential:decider", &key)
                .await
                .unwrap();
        }
        /// Reviews the submitted message; the record and the models asked, in order.
        async fn reviewed(&self, server: &MockProvider) -> (Value, Vec<String>) {
            crate::scheduler::process(self.initial_runtime.clone(), REVIEW.into())
                .await
                .unwrap();
            let asked = server.requests.lock().await;
            let models = asked
                .iter()
                .map(|r| r["model"].as_str().unwrap().to_owned());
            (self.record().await, models.collect())
        }
    }
    /// On the built-in Designer the person it works for pays, so a review that names nobody is
    /// refused there before any access is read, instead of running as the account that keeps the
    /// chat. Other agents' owners pay whoever asked.
    #[tokio::test]
    async fn a_designer_review_without_a_requester_is_refused() {
        let server = mock_models("denied", r#"{"verdict":"acceptable"}"#, false).await;
        let fixture = Fixture::new(server.endpoint.clone()).await;
        fixture.submit().await;
        let refusal = |agent: &'static str, requester: Value| {
            let record = json!({"session_id":SESSION,"agent_id":agent,
                "run":{"session_id":SESSION,"agent_id":agent,"requester_user_id":requester}});
            let runtime = &fixture.initial_runtime;
            async move {
                let scope = runtime.review_scope(&record).await;
                scope.err().map(|error| error.to_string())
            }
        };
        let missing = Some("Review requester missing".to_owned());
        let designer = webagent_configuration::designer::AGENT;
        for nobody in [Value::Null, json!("")] {
            assert_eq!(refusal(designer, nobody.clone()).await, missing);
            assert_ne!(refusal(AGENT, nobody).await, missing);
        }
        assert_ne!(refusal(designer, json!(REQUESTER)).await, missing);
        assert_eq!(refusal(AGENT, json!(REQUESTER)).await, None);
    }
    /// The decision model decides when sure; otherwise the text model does, which here says the
    /// opposite of a sure decision.
    #[tokio::test]
    async fn the_text_model_decides_only_what_the_decision_model_leaves_open() {
        let (yes, no) = (
            r#"{"verdict":"acceptable"}"#,
            r#"{"verdict":"unacceptable"}"#,
        );
        for (decision, text, status, by, calls) in [
            ("acceptable 0.99", no, "acceptable", "decision", 1),
            ("unacceptable 0.99", yes, "unacceptable", "decision", 1),
            ("acceptable 0.51", no, "unacceptable", "text", 2),
            ("unacceptable 0.51", yes, "acceptable", "text", 2),
            ("unclear 0.99", yes, "acceptable", "text", 2),
            ("denied", yes, "acceptable", "text", 2),
            ("slow", yes, "acceptable", "text", 2),
        ] {
            let server = mock_models(decision, text, false).await;
            let fixture = Fixture::new(server.endpoint.clone()).await;
            fixture.add_decider(false).await;
            fixture.submit().await;
            let (record, asked) = fixture.reviewed(&server).await;
            assert_eq!(record["status"], status, "{decision}");
            assert_eq!(record["by"], by, "{decision}");
            assert_eq!(asked.len(), calls, "{decision}");
            assert_eq!(asked[0], "fixture-decider");
            assert_eq!(record["decision"]["left_open"].is_null(), by == "decision");
            assert!(record["decision"]["elapsed_ms"].is_u64());
            assert_eq!(
                fixture.admissions().await,
                i64::from(status == "acceptable")
            );
            let body = server.requests.lock().await[0].to_string();
            for part in [CRITERIA, MESSAGE, "Approved before"] {
                assert!(body.contains(part), "{part}");
            }
        }
    }
    #[tokio::test]
    async fn a_failing_decision_model_hands_over_to_its_own_backup() {
        let server = mock_models("denied", r#"{"verdict":"acceptable"}"#, false).await;
        let fixture = Fixture::new(server.endpoint.clone()).await;
        fixture.add_decider(true).await;
        fixture.submit().await;
        let (record, asked) = fixture.reviewed(&server).await;
        assert_eq!(asked, ["fixture-decider", "fixture-decider-backup"]);
        assert_eq!(record["status"], "unacceptable");
        assert_eq!(record["decision"]["model"], "fixture-decider-backup");
    }
    /// "None", a review from before this job had a decision model, and a model taken off the job
    /// while the message waited: only the text model is asked.
    #[tokio::test]
    async fn without_a_decision_model_the_text_model_reviews_alone() {
        for case in ["none", "older", "removed"] {
            let server =
                mock_models("unacceptable 0.99", r#"{"verdict":"acceptable"}"#, false).await;
            let fixture = Fixture::new(server.endpoint.clone()).await;
            fixture.add_decider(false).await;
            let choose_none = |catalog: &mut Catalog| {
                let roster = catalog.agent_models.get_mut(AGENT).unwrap();
                let none = RoleAssignment::new("");
                roster.roles.insert(ModelRole::ReviewDecision, none);
            };
            if case == "none" {
                fixture.edit_models(choose_none).await;
            }
            fixture.submit().await;
            let key = format!("manager_review:{REVIEW}");
            let mut record = fixture.record().await;
            assert_eq!(record["decision_plan"].is_null(), case == "none");
            if case == "older" {
                record.as_object_mut().unwrap().remove("decision_plan");
                fixture.storage.put_user(&key, &record).await.unwrap();
            }
            if case == "removed" {
                fixture.edit_models(choose_none).await;
            }
            let (record, asked) = fixture.reviewed(&server).await;
            assert_eq!(asked, ["fixture-model"], "{case}");
            assert_eq!(record["status"], "acceptable", "{case}");
        }
    }
    /// The decision model read the message, so an outage of the text model does not pass it on.
    #[tokio::test]
    async fn an_unsure_decision_is_not_an_unanswered_review() {
        for (decision, passed) in [("unacceptable 0.6", false), ("denied", true)] {
            let server = mock_models(decision, "denied", false).await;
            let fixture = Fixture::new(server.endpoint.clone()).await;
            fixture.add_decider(false).await;
            fixture
                .edit_settings(|settings| settings["allow_unreviewed"] = json!(true))
                .await;
            fixture.submit().await;
            let (record, _) = fixture.reviewed(&server).await;
            assert_eq!(record["not_reviewed"] == true, passed, "{decision}");
            assert_eq!(fixture.admissions().await, i64::from(passed), "{decision}");
        }
    }
    #[tokio::test]
    async fn a_backup_model_decides_when_the_first_gives_no_verdict() {
        let server = mock_provider("I think this is fine", false).await;
        let fixture = Fixture::new(server.endpoint.clone()).await;
        fixture.add_backup().await;
        fixture.submit().await;
        crate::scheduler::process(fixture.initial_runtime.clone(), REVIEW.into())
            .await
            .unwrap();
        assert_eq!(fixture.record().await["status"], "acceptable");
        assert_eq!(fixture.admissions().await, 1);
        let models: Vec<_> = server
            .requests
            .lock()
            .await
            .iter()
            .map(|request| request["model"].clone())
            .collect();
        assert_eq!(models, ["fixture-model", "fixture-model", "fixture-backup"]);
        // Every answer cost something.
        assert_eq!(fixture.storage.usage.load(Ordering::SeqCst), 3);
    }
    /// Which failures ask the backup model, and which keep the message counted.
    #[tokio::test]
    async fn only_a_content_refusal_ends_the_review_before_the_backup() {
        // (first model, status with a backup, models asked, counted without a backup)
        for (answer, status, asked, counted) in [
            ("denied", "acceptable", 2, false),
            ("incomplete:max_output_tokens", "acceptable", 2, true),
            ("incomplete:content_filter", "review_error", 1, true),
        ] {
            for backup in [true, false] {
                let server = mock_provider(answer, false).await;
                let fixture = Fixture::new(server.endpoint.clone()).await;
                if backup {
                    fixture.add_backup().await;
                }
                fixture.submit().await;
                crate::scheduler::process(fixture.initial_runtime.clone(), REVIEW.into())
                    .await
                    .unwrap();
                let record = fixture.record().await;
                let calls = server.requests.lock().await.len();
                if backup {
                    assert_eq!(
                        (record["status"].as_str(), calls),
                        (Some(status), asked),
                        "{answer}"
                    );
                } else {
                    assert_eq!(
                        (record["status"].as_str(), calls),
                        (Some("review_error"), 1),
                        "{answer}"
                    );
                    assert_eq!(record["answered"] == true, counted, "{answer}");
                }
            }
        }
    }
    /// The owner's choice passes a message on only when no model answered; a message that makes
    /// the review fail by itself is held back whatever the choice.
    #[tokio::test]
    async fn an_unanswered_review_passes_the_message_on_only_by_the_owners_choice() {
        for (answer, allowed, passed) in [
            ("denied", true, true),
            ("denied", false, false),
            ("not a verdict", true, false),
            ("incomplete:max_output_tokens", true, false),
            ("incomplete:content_filter", true, false),
            ("failed:context_length_exceeded", true, false),
            (r#"{"verdict":"unacceptable"}"#, true, false),
        ] {
            let server = mock_provider(answer, false).await;
            let fixture = Fixture::new(server.endpoint.clone()).await;
            fixture
                .edit_settings(|settings| settings["allow_unreviewed"] = json!(allowed))
                .await;
            fixture.submit().await;
            crate::scheduler::process(fixture.initial_runtime.clone(), REVIEW.into())
                .await
                .unwrap();
            let record = fixture.record().await;
            assert_eq!(record["status"] == "acceptable", passed, "{answer}");
            assert_eq!(record["not_reviewed"] == true, passed, "{answer}");
            assert_eq!(fixture.admissions().await, i64::from(passed), "{answer}");
            let view = fixture.runtime.repository().public(&record);
            // Its sender is not told; `decorate` marks the row for those who manage the agent.
            assert!(view["not_reviewed"].is_null(), "{answer}");
            let mut rows = [json!({"role":"user","run_id":REVIEW})];
            let decorated = fixture.runtime.repository().decorate(&mut rows).await;
            decorated.unwrap();
            assert_eq!(rows[0]["not_reviewed"] == true, passed, "{answer}");
            assert!(!passed || view["verdict"].is_null());
        }
    }
    /// The message's pictures reach the text model as images, and a picture that cannot be read
    /// fails the review instead of being left out.
    #[tokio::test]
    async fn the_text_model_sees_the_pictures_of_a_message() {
        for (pictures, status, calls) in [
            (json!(["AAAA", "BBBB"]), "acceptable", 1),
            (json!(["missing"]), "review_error", 0),
        ] {
            let server = mock_provider(r#"{"verdict":"acceptable"}"#, false).await;
            let fixture = Fixture::new(server.endpoint.clone()).await;
            fixture.submit().await;
            let mut record = fixture.record().await;
            record["pictures"] = pictures;
            let key = format!("manager_review:{REVIEW}");
            fixture.storage.put_user(&key, &record).await.unwrap();
            let (record, asked) = fixture.reviewed(&server).await;
            assert_eq!(record["status"], status);
            assert_eq!(asked.len(), calls);
            if calls == 1 {
                let input = server.requests.lock().await[0]["input"].to_string();
                for url in ["data:image/png;base64,AAAA", "data:image/png;base64,BBBB"] {
                    assert!(input.contains(url), "{url}");
                }
            }
        }
    }
    /// The settings page's test asks with the live request, and stores nothing.
    #[tokio::test]
    async fn a_trial_review_decides_without_a_chat_or_a_record() {
        use crate::{incoming_message::Earlier, Verdict};
        for (answer, expected) in [
            (r#"{"verdict":"acceptable"}"#, Some(Verdict::Acceptable)),
            (r#"{"verdict":"unacceptable"}"#, Some(Verdict::Unacceptable)),
            ("denied", None),
        ] {
            let server = mock_provider(answer, false).await;
            let fixture = Fixture::new(server.endpoint.clone()).await;
            let mut runtime = fixture.runtime.clone();
            assert!(runtime
                .try_message(
                    AGENT,
                    "trial-1",
                    "Typed criteria",
                    Default::default(),
                    "light blue"
                )
                .await
                .is_err());
            assert!(server.requests.lock().await.is_empty());
            runtime.session = None;
            runtime.authority.session = None;
            runtime.trial = Some(vec![Earlier {
                agent: true,
                text: "Which color?".into(),
            }]);
            let judged = runtime
                .try_message(
                    AGENT,
                    "trial-1",
                    "Typed criteria",
                    Default::default(),
                    "light blue",
                )
                .await;
            assert_eq!(
                judged.ok().map(|(verdict, _)| verdict),
                expected,
                "{answer}"
            );
            let asked = server.requests.lock().await[0].to_string();
            for part in ["Typed criteria", "light blue", "Which color?"] {
                assert!(asked.contains(part), "{part}");
            }
            assert!(fixture
                .storage
                .user_document("manager_review:trial-1")
                .await
                .unwrap()
                .is_none());
            assert_eq!(fixture.admissions().await, 0);
        }
    }
    #[tokio::test]
    async fn a_refused_message_carries_the_owners_words() {
        for (rejection, shown) in [("  Ask us about clothes.  ", true), (" ", false)] {
            let server = mock_provider(r#"{"verdict":"unacceptable"}"#, false).await;
            let fixture = Fixture::new(server.endpoint.clone()).await;
            fixture
                .edit_settings(|settings| settings["rejection"] = json!(rejection))
                .await;
            fixture.submit().await;
            let waiting = fixture.runtime.repository().public(&fixture.record().await);
            assert!(waiting["notice"].is_null());
            crate::scheduler::process(fixture.initial_runtime.clone(), REVIEW.into())
                .await
                .unwrap();
            let view = fixture.runtime.repository().public(&fixture.record().await);
            assert_eq!(view["status"], "unacceptable");
            assert_eq!(view["notice"] == "Ask us about clothes.", shown);
        }
    }
    #[tokio::test]
    async fn only_a_change_of_the_review_model_withdraws_a_running_review() {
        for (reassigned, status) in [(false, "acceptable"), (true, "review_error")] {
            let server = mock_provider(r#"{"verdict":"acceptable"}"#, true).await;
            let fixture = Fixture::new(server.endpoint.clone()).await;
            fixture.submit().await;
            let pending = tokio::spawn(crate::scheduler::process(
                fixture.initial_runtime.clone(),
                REVIEW.into(),
            ));
            tokio::time::timeout(Duration::from_secs(5), server.arrived.notified())
                .await
                .unwrap();
            // Both change the roster's revision; only the second changes who reviews.
            fixture.add_backup().await;
            if reassigned {
                fixture
                    .edit_models(|catalog| {
                        let roster = catalog.agent_models.get_mut(AGENT).unwrap();
                        roster.aliases.clear();
                        roster
                            .roles
                            .insert(ModelRole::Manager, RoleAssignment::new("fixture-backup"));
                    })
                    .await;
            }
            server.release.notify_one();
            pending.await.unwrap().unwrap();
            assert_eq!(fixture.record().await["status"], status);
        }
    }
    #[tokio::test]
    async fn process_uses_real_system_transport_and_rejects_malformed_verdict() {
        // An unreadable verdict is asked for once more.
        for (answer, status, admitted, calls) in [
            (r#"{"verdict":"acceptable"}"#, "acceptable", 1, 1),
            ("acceptable", "review_error", 0, 2),
        ] {
            let server = mock_provider(answer, false).await;
            let fixture = Fixture::new(server.endpoint.clone()).await;
            fixture.submit().await;
            crate::scheduler::process(fixture.initial_runtime.clone(), REVIEW.into())
                .await
                .unwrap();
            assert_request(&server, calls).await;
            let record = fixture.record().await;
            assert_eq!(record["status"], status);
            assert_eq!(fixture.admissions().await, admitted);
            assert_eq!(
                fixture
                    .storage
                    .user_document(&format!("run:{REVIEW}"))
                    .await
                    .unwrap()
                    .is_some(),
                admitted == 1
            );
            assert!(fixture
                .storage
                .user_document(&format!("manager_pending:{SESSION}"))
                .await
                .unwrap()
                .is_none());
            assert_eq!(fixture.storage.usage.load(Ordering::SeqCst), calls as u64);
            assert!(!fixture
                .runtime
                .repository()
                .public(&record)
                .to_string()
                .contains(CRITERIA));
            fixture.check_authority_trace();
            crate::scheduler::process(fixture.initial_runtime.clone(), REVIEW.into())
                .await
                .unwrap();
            assert_eq!(server.requests.lock().await.len(), calls);
            assert_eq!(fixture.admissions().await, admitted);
        }
    }
    #[tokio::test]
    async fn process_discards_late_response_after_same_criteria_restored_revision_change() {
        let server = mock_provider(r#"{"verdict":"acceptable"}"#, true).await;
        let fixture = Fixture::new(server.endpoint.clone()).await;
        fixture.submit().await;
        let pending = tokio::spawn(crate::scheduler::process(
            fixture.initial_runtime.clone(),
            REVIEW.into(),
        ));
        tokio::time::timeout(Duration::from_secs(5), server.arrived.notified())
            .await
            .unwrap();
        fixture
            .update_criteria("Changed private fixture criteria", 2)
            .await;
        fixture.update_criteria(CRITERIA, 3).await;
        server.release.notify_one();
        pending.await.unwrap().unwrap();
        assert_request(&server, 1).await;
        let record = fixture.record().await;
        assert_eq!(record["status"], "review_error");
        assert_eq!(fixture.admissions().await, 0);
        assert!(fixture
            .storage
            .user_document(&format!("run:{REVIEW}"))
            .await
            .unwrap()
            .is_none());
        assert_eq!(fixture.storage.usage.load(Ordering::SeqCst), 1);
        assert!(!fixture
            .runtime
            .repository()
            .public(&record)
            .to_string()
            .contains(CRITERIA));
        fixture.check_authority_trace();
        crate::scheduler::process(fixture.initial_runtime.clone(), REVIEW.into())
            .await
            .unwrap();
        assert_eq!(server.requests.lock().await.len(), 1);
    }
}
