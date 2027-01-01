use super::*;
use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit, Nonce};
use serde_json::json;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};
#[derive(Clone)]
pub(crate) struct Storage {
    // One user database stands in for every account's own; records carry their owner.
    pub app: SqlitePool,
    pub accounts: SqlitePool,
    pub agent: SqlitePool,
    pub user: SqlitePool,
    cipher: Aes256Gcm,
    nonce: Arc<AtomicU64>,
    pub reads: Arc<AtomicU64>,
    /// Each account's own model database, opened on first use under its own key.
    root: std::path::PathBuf,
    user_models: Arc<tokio::sync::Mutex<std::collections::HashMap<String, UserModels>>>,
}
/// A per-account fixture key: a record sealed for one account fails to open for another.
fn account_cipher(user: &str) -> Aes256Gcm {
    let mut key = [27u8; 32];
    for (i, b) in user.bytes().enumerate() {
        key[i % 32] ^= b.wrapping_add(i as u8);
    }
    key[31] ^= 0x5a;
    Aes256Gcm::new_from_slice(&key).unwrap()
}
fn account_seal(cipher: &Aes256Gcm, nonce: &AtomicU64, value: &Value) -> Result<Vec<u8>> {
    let mut iv = [0; 12];
    iv[4..].copy_from_slice(&nonce.fetch_add(1, Ordering::Relaxed).to_be_bytes());
    let mut data = iv.to_vec();
    data.extend(
        cipher
            .encrypt(Nonce::from_slice(&iv), serde_json::to_vec(value)?.as_ref())
            .map_err(|_| anyhow!("Encryption failed"))?,
    );
    Ok(data)
}
fn account_unseal(cipher: &Aes256Gcm, data: &[u8]) -> Result<Value> {
    if data.len() < 28 {
        return Err(anyhow!("Invalid encrypted record"));
    }
    let bytes = cipher
        .decrypt(Nonce::from_slice(&data[..12]), &data[12..])
        .map_err(|_| anyhow!("Model record authentication failed"))?;
    Ok(serde_json::from_slice(&bytes)?)
}
impl RecordCodec for Storage {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        let mut nonce = [0; 12];
        nonce[4..].copy_from_slice(&self.nonce.fetch_add(1, Ordering::Relaxed).to_be_bytes());
        let mut data = nonce.to_vec();
        data.extend(
            self.cipher
                .encrypt(
                    Nonce::from_slice(&nonce),
                    serde_json::to_vec(value)?.as_ref(),
                )
                .map_err(|_| anyhow!("Encryption failed"))?,
        );
        Ok(data)
    }
    fn unseal(&self, data: &[u8]) -> Result<Value> {
        if data.len() < 28 {
            return Err(anyhow!("Invalid encrypted record"));
        }
        let bytes = self
            .cipher
            .decrypt(Nonce::from_slice(&data[..12]), &data[12..])
            .map_err(|_| anyhow!("Storage authentication failed"))?;
        Ok(serde_json::from_slice(&bytes)?)
    }
    fn seal_account(&self, value: &Value) -> Result<Vec<u8>> {
        self.seal(value)
    }
    fn unseal_account(&self, value: &[u8]) -> Result<Value> {
        self.unseal(value)
    }
    fn encode_application(&self, value: &Value) -> Result<Vec<u8>> {
        self.seal(value)
    }
}
impl RuntimeStorage for Storage {
    fn open_group(
        &self,
        _: webagent_access::client_accounts::AccountsId,
    ) -> webagent_access::client_accounts::Opening<'_> {
        Box::pin(async { Err(anyhow!("No client groups in this fixture")) })
    }
    // The fixture keeps model records beside the application ones, under its one key.
    fn models_pool(&self) -> &SqlitePool {
        &self.app
    }
    fn models_seal(&self, value: &Value) -> Result<Vec<u8>> {
        self.seal(value)
    }
    fn models_unseal(&self, data: &[u8]) -> Result<Value> {
        self.unseal(data)
    }
    fn user_models<'a>(
        &'a self,
        user: &'a str,
    ) -> impl Future<Output = Result<UserModels>> + Send + 'a {
        async move {
            self.reads.fetch_add(1, Ordering::Relaxed);
            let mut open = self.user_models.lock().await;
            if let Some(found) = open.get(user) {
                return Ok(found.clone());
            }
            let pool = SqlitePoolOptions::new()
                .max_connections(4)
                .connect_with(
                    SqliteConnectOptions::new()
                        .filename(self.root.join(format!("models-{user}.db")))
                        .create_if_missing(true)
                        .journal_mode(SqliteJournalMode::Wal)
                        .busy_timeout(std::time::Duration::from_secs(5)),
                )
                .await?;
            sqlx::raw_sql("CREATE TABLE IF NOT EXISTS docs(key TEXT PRIMARY KEY,value BLOB);
                CREATE TABLE IF NOT EXISTS events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT,kind TEXT,payload BLOB);")
                .execute(&pool)
                .await?;
            let cipher = Arc::new(account_cipher(user));
            let nonce = self.nonce.clone();
            let sealing = cipher.clone();
            let db = UserModels::new(
                user,
                pool,
                move |value| account_seal(&sealing, &nonce, value),
                move |data| account_unseal(&cipher, data),
            );
            open.insert(user.to_owned(), db.clone());
            Ok(db)
        }
    }
    fn agent_pool<'a>(
        &'a self,
        agent: &'a str,
    ) -> impl Future<Output = Result<SqlitePool>> + Send + 'a {
        async move {
            if !webagent_access::valid_agent_id(agent) {
                return Err(anyhow!("Invalid agent identity"));
            }
            let found: Option<String> =
                sqlx::query_scalar("SELECT id FROM agent_directory WHERE id=?")
                    .bind(agent)
                    .fetch_optional(&self.app)
                    .await?;
            if found.is_none() {
                return Err(anyhow!("Agent not found"));
            }
            Ok(self.agent.clone())
        }
    }
    fn user_pool<'a>(
        &'a self,
        _user: &'a str,
    ) -> impl Future<Output = Result<SqlitePool>> + Send + 'a {
        async move { Ok(self.user.clone()) }
    }
}
pub(crate) struct Fixture {
    pub root: tempfile::TempDir,
    pub storage: Storage,
}
impl Fixture {
    pub fn repo(&self) -> Repository<'_, Storage> {
        self.repo_as("admin")
    }
    /// A repository acting as `actor`.
    pub fn repo_as<'a>(&'a self, actor: &'a str) -> Repository<'a, Storage> {
        Repository::new(
            self.root.path(),
            &self.storage.app,
            &self.storage.accounts,
            &self.storage.agent,
            "shared_default",
            actor,
            &self.storage,
        )
    }
    /// Register agent `id` owned by `owner` (directory, metadata and owner membership).
    pub async fn add_agent(&self, id: &str, owner: &str) {
        sqlx::query("INSERT INTO agent_directory VALUES(?,?)")
            .bind(id)
            .bind(owner)
            .execute(&self.storage.app)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO agents(id,status,metadata,revision,updated_at) VALUES(?,'active',?,1,0)",
        )
        .bind(id)
        .bind(self.storage.seal(&json!({"owner_id":owner})).unwrap())
        .execute(&self.storage.agent)
        .await
        .unwrap();
        let value = json!({"user_id":owner,"agent_id":id,"relationship":"owner","agent_administrator":false,"revision":1});
        sqlx::query("INSERT INTO agent_memberships VALUES(?,?,?)")
            .bind(owner)
            .bind(id)
            .bind(self.storage.seal(&value).unwrap())
            .execute(&self.storage.agent)
            .await
            .unwrap();
    }
    pub async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        async fn pool(path: std::path::PathBuf) -> SqlitePool {
            SqlitePoolOptions::new()
                .max_connections(4)
                .connect_with(
                    SqliteConnectOptions::new()
                        .filename(path)
                        .create_if_missing(true)
                        .journal_mode(SqliteJournalMode::Wal)
                        .busy_timeout(std::time::Duration::from_secs(5)),
                )
                .await
                .unwrap()
        }
        let app = pool(root.path().join("app.db")).await;
        let accounts = pool(root.path().join("accounts.db")).await;
        let agent = pool(root.path().join("agent.db")).await;
        let user = pool(root.path().join("user.db")).await;
        sqlx::raw_sql("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB);")
            .execute(&user)
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB);
            CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT,kind TEXT,payload BLOB);
            CREATE TABLE user_accounts(user_id TEXT PRIMARY KEY,username TEXT,value BLOB,auth_epoch INTEGER NOT NULL DEFAULT 0);
            CREATE TABLE user_profiles(user_id TEXT PRIMARY KEY,value BLOB);").execute(&accounts).await.unwrap();
        sqlx::raw_sql("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB);
            CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT,kind TEXT,payload BLOB);
            CREATE TABLE agent_directory(id TEXT PRIMARY KEY,owner_id TEXT); CREATE TABLE account_index(user_id TEXT PRIMARY KEY,accounts_id TEXT NOT NULL,pending INTEGER NOT NULL DEFAULT 0);
            CREATE TABLE agent_memberships(user_id TEXT,agent_id TEXT,value BLOB,PRIMARY KEY(user_id,agent_id));
            CREATE TABLE entitlement_tiers(tier_id TEXT PRIMARY KEY,revision INTEGER,value BLOB);").execute(&app).await.unwrap();
        webagent_access::billing_link::schema(&app, &accounts)
            .await
            .unwrap();
        webagent_usage::catalog_calls::schema(&app).await.unwrap();
        sqlx::raw_sql("CREATE TABLE agents(id TEXT PRIMARY KEY,status TEXT,metadata BLOB,revision INTEGER,updated_at INTEGER,accounts_id TEXT NOT NULL DEFAULT 'app_accounts');
            CREATE TABLE agent_memberships(user_id TEXT,agent_id TEXT,value BLOB,PRIMARY KEY(user_id,agent_id));
            CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB);").execute(&agent).await.unwrap();
        let storage = Storage {
            app,
            accounts,
            agent,
            user,
            cipher: Aes256Gcm::new_from_slice(&[27; 32]).unwrap(),
            nonce: Arc::new(AtomicU64::new(1)),
            reads: Arc::new(AtomicU64::new(0)),
            root: root.path().to_owned(),
            user_models: Arc::default(),
        };
        let f = Self { root, storage };
        let repo = f.repo();
        let access = repo.access();
        access.init_access_policy(None).unwrap();
        let basic = json!({"id":"free","revision":1,"max_sessions":10,"max_active_runs":10});
        let mut operator = basic.clone();
        operator["id"] = json!("administrator");
        access.write_access_policy(&json!({"schema_version":1,"registration":"open","revision":1,"tiers":{"free":basic,"administrator":operator}})).unwrap();
        for (id, role, tier) in [
            ("admin", "administrator", "administrator"),
            ("alice", "user", "free"),
        ] {
            let value = json!({"user_id":id,"username":id,"status":"active","role":role,"tier_id":tier,"access_revision":1,"generation":"initial","is_approved":true});
            sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES(?,?,?)")
                .bind(id)
                .bind(id)
                .bind(f.storage.seal(&value).unwrap())
                .execute(&f.storage.accounts)
                .await
                .unwrap();
            sqlx::query("INSERT INTO user_profiles VALUES(?,?)")
                .bind(id)
                .bind(f.storage.seal(&json!({"is_admin":id=="admin"})).unwrap())
                .execute(&f.storage.accounts)
                .await
                .unwrap();
        }
        sqlx::query("INSERT INTO agent_directory VALUES('shared_default','admin')")
            .execute(&f.storage.app)
            .await
            .unwrap();
        sqlx::query("INSERT INTO agents(id,status,metadata,revision,updated_at) VALUES('shared_default','active',?,1,0)")
            .bind(f.storage.seal(&json!({"owner_id":"admin"})).unwrap())
            .execute(&f.storage.agent)
            .await
            .unwrap();
        for (id, relationship, administrator) in
            [("admin", "owner", false), ("alice", "member", true)]
        {
            let value = json!({"user_id":id,"agent_id":"shared_default","relationship":relationship,"agent_administrator":administrator,"revision":1});
            sqlx::query("INSERT INTO agent_memberships VALUES(?,'shared_default',?)")
                .bind(id)
                .bind(f.storage.seal(&value).unwrap())
                .execute(&f.storage.agent)
                .await
                .unwrap();
        }
        f
    }
}
/// Alice's partition with one connection and one model.
pub(crate) fn byo_catalog() -> crate::model_selection::Catalog {
    use crate::model_selection::*;
    use std::collections::BTreeSet;
    let mut catalog = Catalog {
        owner_id: "alice".into(),
        ..Catalog::default()
    };
    catalog.connections.insert(
        "connection".into(),
        Connection {
            id: "connection".into(),
            owner_id: "alice".into(),
            transport: Transport::DEEPSEEK,
            credential_ref: "provider_credential:synthetic".into(),
            allowed_agents: BTreeSet::new(),
            revision: 1,
            revoked: false,
        },
    );
    catalog.entries.insert(
        "model".into(),
        ModelEntry {
            id: "model".into(),
            owner_id: "alice".into(),
            connection_id: "connection".into(),
            upstream_model: "model-a".into(),
            display_name: "Model".into(),
            capabilities: BTreeSet::from(["text".into()]),
            allowed_agents: BTreeSet::new(),
            bridge_clients: Vec::new(),
            bridge_route: None,
            auto_resume_on_usage_reset: false,
            revision: 1,
        },
    );
    catalog
}
