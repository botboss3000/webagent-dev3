//! Borrowed, already scoped resources. Storage retains keys, routing and live encryption policy.
use anyhow::{anyhow, Result};
use serde_json::Value;
use sqlx::SqlitePool;
use std::path::Path;
/// Existing Storage encoding operations only; Access SQL and decisions are never callbacks.
pub trait RecordCodec: Sync {
    fn seal(&self, value: &Value) -> Result<Vec<u8>>;
    fn unseal(&self, value: &[u8]) -> Result<Value>;
    /// Account records, which have a key of their own once they have a file of their own. No
    /// default: an implementation that forgot it would write records nobody can read.
    fn seal_account(&self, value: &Value) -> Result<Vec<u8>>;
    fn unseal_account(&self, value: &[u8]) -> Result<Value>;
    fn encode_application(&self, value: &Value) -> Result<Vec<u8>>;
    fn seal_agent(&self, value: &Value) -> Result<Vec<u8>> {
        self.seal(value)
    }
    fn unseal_agent(&self, value: &[u8]) -> Result<Value> {
        self.unseal(value)
    }
    fn seal_agent_for(&self, _agent: &str, value: &Value) -> Result<Vec<u8>> {
        self.seal_agent(value)
    }
    fn unseal_agent_for(&self, _agent: &str, value: &[u8]) -> Result<Value> {
        self.unseal_agent(value)
    }
    /// The session record `session:{sid}` as `connection` sees it (in a transaction: that
    /// transaction's snapshot, its own writes included). A storage handle that keeps decrypted
    /// session records answers from a copy only when the record's write counter, read on the
    /// same connection, equals the copy's (stream B6); this default reads and decrypts.
    fn session_record_in<'a>(
        &'a self,
        connection: &'a mut sqlx::SqliteConnection,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        async move {
            let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(format!("session:{sid}"))
                .fetch_optional(connection)
                .await?;
            raw.map(|raw| self.unseal(&raw)).transpose()
        }
    }
}
pub(crate) struct AccountsCodec<'a, C: RecordCodec>(&'a C);
impl<C: RecordCodec> webagent_accounts::RecordCodec for AccountsCodec<'_, C> {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        self.0.seal_account(value)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        self.0.unseal_account(value)
    }
    fn seal_app(&self, value: &Value) -> Result<Vec<u8>> {
        self.0.seal(value)
    }
    fn unseal_app(&self, value: &[u8]) -> Result<Value> {
        self.0.unseal(value)
    }
}
pub struct Repository<'a, C: RecordCodec> {
    pub(crate) root: &'a Path,
    pub(crate) app_pool: &'a SqlitePool,
    /// The account records; reached through [`Self::accounts`].
    pub(crate) accounts_pool: &'a SqlitePool,
    pub(crate) agent_pool: &'a SqlitePool,
    agent_id: &'a str,
    actor_id: &'a str,
    pub(crate) codec: &'a C,
    accounts_codec: AccountsCodec<'a, C>,
    /// How to read a caller who belongs to a client group (`client_accounts.rs`).
    pub(crate) open_group: Option<crate::client_accounts::OpenGroup<C>>,
}
impl<'a, C: RecordCodec> Repository<'a, C> {
    /// Trusted root composition supplies existing pools with their bound agent identity.
    pub fn new(
        root: &'a Path,
        app_pool: &'a SqlitePool,
        accounts_pool: &'a SqlitePool,
        agent_pool: &'a SqlitePool,
        agent_id: &'a str,
        actor_id: &'a str,
        codec: &'a C,
    ) -> Self {
        Self {
            root,
            app_pool,
            accounts_pool,
            agent_pool,
            agent_id,
            actor_id,
            codec,
            accounts_codec: AccountsCodec(codec),
            open_group: None,
        }
    }
    pub(crate) async fn for_agent(&self, id: &str) -> Result<&Self> {
        if id != self.agent_id {
            return Err(anyhow!("Agent storage scope mismatch"));
        }
        Ok(self)
    }
    pub(crate) fn current_user_id(&self) -> &str {
        self.actor_id
    }
    pub(crate) fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        self.codec.seal(value)
    }
    pub(crate) fn unseal(&self, value: &[u8]) -> Result<Value> {
        self.codec.unseal(value)
    }
    pub(crate) fn seal_agent(&self, value: &Value) -> Result<Vec<u8>> {
        self.codec.seal_agent_for(self.agent_id, value)
    }
    pub(crate) fn unseal_agent(&self, value: &[u8]) -> Result<Value> {
        self.codec.unseal_agent_for(self.agent_id, value)
    }
    pub(crate) fn accounts(&self) -> webagent_accounts::Repository<'_, &AccountsCodec<'a, C>> {
        webagent_accounts::Repository::new(self.accounts_pool, self.app_pool, &self.accounts_codec)
    }
    pub async fn account_by_id(&self, id: &str) -> Result<Option<Value>> {
        self.accounts().account_state(id).await
    }
    pub(crate) async fn event(&self, sid: &str, kind: &str, payload: &Value) -> Result<()> {
        debug_assert!(sid.is_empty());
        sqlx::query("INSERT INTO events(session_id,kind,payload) VALUES(?,?,?)")
            .bind(sid)
            .bind(kind)
            .bind(self.codec.encode_application(payload)?)
            .execute(self.app_pool)
            .await?;
        Ok(())
    }
    pub async fn tier_user_ids(&self, tier: &str) -> Result<Vec<String>> {
        let account_ids = self.accounts().all_user_ids().await?;
        let mut ids = Vec::new();
        for id in account_ids {
            if self
                .account_by_id(&id)
                .await?
                .is_some_and(|account| account["tier_id"] == tier)
            {
                ids.push(id);
            }
        }
        ids.extend(self.tier_clients(tier, false).await?);
        Ok(ids)
    }
}

#[cfg(test)]
pub(crate) mod integration_tests {
    use super::*;
    use crate::account_looks;
    use crate::authority::between_reads::{Change, Read, CHANGES};
    use crate::{AccountStatus, Permission, Relationship};
    use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit, Nonce};
    use serde_json::json;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use std::sync::atomic::{AtomicU64, Ordering};

    pub(crate) struct Codec {
        cipher: Aes256Gcm,
        nonce: AtomicU64,
        /// The files of client groups, by group ID.
        pub(crate) groups: std::sync::Mutex<std::collections::HashMap<String, SqlitePool>>,
    }
    impl Codec {
        fn new() -> Self {
            Self {
                cipher: Aes256Gcm::new_from_slice(&[19; 32]).unwrap(),
                nonce: AtomicU64::new(1),
                groups: std::sync::Mutex::default(),
            }
        }
    }
    impl RecordCodec for Codec {
        fn seal(&self, v: &Value) -> Result<Vec<u8>> {
            let mut nonce = [0; 12];
            nonce[4..].copy_from_slice(&self.nonce.fetch_add(1, Ordering::Relaxed).to_be_bytes());
            let mut data = nonce.to_vec();
            data.extend(
                self.cipher
                    .encrypt(Nonce::from_slice(&nonce), serde_json::to_vec(v)?.as_ref())
                    .map_err(|_| anyhow!("Encryption failed"))?,
            );
            Ok(data)
        }
        fn unseal(&self, v: &[u8]) -> Result<Value> {
            if v.len() < 28 {
                return Err(anyhow!("Invalid encrypted record"));
            }
            let bytes = self
                .cipher
                .decrypt(Nonce::from_slice(&v[..12]), &v[12..])
                .map_err(|_| anyhow!("Storage authentication failed"))?;
            Ok(serde_json::from_slice(&bytes)?)
        }
        fn seal_account(&self, value: &Value) -> Result<Vec<u8>> {
            self.seal(value)
        }
        fn unseal_account(&self, value: &[u8]) -> Result<Value> {
            self.unseal(value)
        }
        fn encode_application(&self, v: &Value) -> Result<Vec<u8>> {
            self.seal(v)
        }
    }
    pub(crate) struct Fixture {
        pub(crate) root: tempfile::TempDir,
        pub(crate) app: SqlitePool,
        pub(crate) accounts: SqlitePool,
        pub(crate) agent: SqlitePool,
        pub(crate) codec: Codec,
    }
    impl Fixture {
        /// Adds the signed-out visitors' tier; an account on it is a guest.
        pub(crate) fn add_guest_tier(&self) {
            let repo = self.repo();
            let mut policy = repo.read_access_policy().unwrap();
            let mut guest = policy["tiers"]["free"].clone();
            guest["id"] = json!(crate::ANONYMOUS_TIER);
            policy["tiers"][crate::ANONYMOUS_TIER] = guest;
            repo.write_access_policy(&policy).unwrap();
        }
        pub(crate) fn repo(&self) -> Repository<'_, Codec> {
            Repository::new(
                self.root.path(),
                &self.app,
                &self.accounts,
                &self.agent,
                "shared_default",
                "admin",
                &self.codec,
            )
        }
        pub(crate) async fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            async fn pool(path: std::path::PathBuf) -> SqlitePool {
                SqlitePoolOptions::new()
                    .max_connections(1)
                    .connect_with(
                        SqliteConnectOptions::new()
                            .filename(path)
                            .create_if_missing(true),
                    )
                    .await
                    .unwrap()
            }
            let app = pool(root.path().join("app.db")).await;
            let accounts = pool(root.path().join("accounts.db")).await;
            let agent = pool(root.path().join("agent.db")).await;
            sqlx::raw_sql("CREATE TABLE user_accounts(user_id TEXT PRIMARY KEY,username TEXT,value BLOB,auth_epoch INTEGER NOT NULL DEFAULT 0);
                CREATE TABLE user_profiles(user_id TEXT PRIMARY KEY,value BLOB);
                CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT,kind TEXT,payload BLOB);
                CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB);").execute(&accounts).await.unwrap();
            sqlx::raw_sql("CREATE TABLE agent_directory(id TEXT PRIMARY KEY,owner_id TEXT);
                CREATE TABLE account_index(user_id TEXT PRIMARY KEY,accounts_id TEXT NOT NULL,pending INTEGER NOT NULL DEFAULT 0);
                CREATE TABLE account_groups(accounts_id TEXT PRIMARY KEY,owner_id TEXT,file_id TEXT,state TEXT);
                CREATE TABLE agent_memberships(user_id TEXT,agent_id TEXT,value BLOB,PRIMARY KEY(user_id,agent_id));
                CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT,kind TEXT,payload BLOB);
                CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB);").execute(&app).await.unwrap();
            crate::billing_link::schema(&app, &accounts).await.unwrap();
            webagent_usage::catalog_calls::schema(&app).await.unwrap();
            sqlx::raw_sql("CREATE TABLE agents(id TEXT PRIMARY KEY,status TEXT,metadata BLOB,revision INTEGER,updated_at INTEGER,accounts_id TEXT NOT NULL DEFAULT 'app_accounts');
                CREATE TABLE agent_memberships(user_id TEXT,agent_id TEXT,value BLOB,PRIMARY KEY(user_id,agent_id));
                CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB);").execute(&agent).await.unwrap();
            let f = Self {
                root,
                app,
                accounts,
                agent,
                codec: Codec::new(),
            };
            let repo = f.repo();
            repo.keep_audit_times().await.unwrap();
            repo.init_access_policy(None).unwrap();
            let basic = json!({"id":"free","revision":1,"max_sessions":10,"max_active_runs":10});
            let mut operator = basic.clone();
            operator["id"] = json!("administrator");
            repo.write_access_policy(&json!({"schema_version":1,"registration":"open","revision":1,"tiers":{"free":basic,"administrator":operator},"extension":{"preserve":true}})).unwrap();
            for (id, role, tier) in [
                ("admin", "administrator", "administrator"),
                ("alice", "user", "free"),
                ("guest_test", "guest", "free"),
            ] {
                let value = json!({"user_id":id,"username":id,"status":"active","role":role,"tier_id":tier,"access_revision":1,"generation":"initial","is_approved":true});
                sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES(?,?,?)")
                    .bind(id)
                    .bind(id)
                    .bind(f.codec.seal(&value).unwrap())
                    .execute(&f.accounts)
                    .await
                    .unwrap();
                sqlx::query("INSERT INTO user_profiles VALUES(?,?)")
                    .bind(id)
                    .bind(f.codec.seal(&json!({"is_admin":id=="admin"})).unwrap())
                    .execute(&f.accounts)
                    .await
                    .unwrap();
            }
            sqlx::query("INSERT INTO agent_directory VALUES('shared_default','admin')")
                .execute(&f.app)
                .await
                .unwrap();
            sqlx::query("INSERT INTO agents(id,status,metadata,revision,updated_at) VALUES('shared_default','active',?,1,0)")
                .bind(f.codec.seal(&json!({"owner_id":"admin"})).unwrap())
                .execute(&f.agent)
                .await
                .unwrap();
            for (id, relationship) in [("admin", "owner"), ("alice", "member")] {
                let value = json!({"user_id":id,"agent_id":"shared_default","relationship":relationship,"revision":1});
                sqlx::query("INSERT INTO agent_memberships VALUES(?,'shared_default',?)")
                    .bind(id)
                    .bind(f.codec.seal(&value).unwrap())
                    .execute(&f.agent)
                    .await
                    .unwrap();
            }
            f
        }
    }

    #[tokio::test]
    async fn policy_file_lock_serializes_cas_and_preserves_extensions_and_mode() {
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new().await;
        let path = f.repo().access_policy_path();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let mut handles = Vec::new();
        for mode in ["open", "restricted"] {
            let barrier = barrier.clone();
            let root = f.root.path().to_owned();
            let app = f.app.clone();
            let accounts = f.accounts.clone();
            let agent = f.agent.clone();
            handles.push(std::thread::spawn(move || {
                let codec = Codec::new();
                let repo = Repository::new(
                    &root,
                    &app,
                    &accounts,
                    &agent,
                    "shared_default",
                    "admin",
                    &codec,
                );
                barrier.wait();
                repo.set_registration_policy_revision(mode, Some(1)).is_ok()
            }));
        }
        assert_eq!(
            handles
                .into_iter()
                .map(|h| h.join().unwrap() as u8)
                .sum::<u8>(),
            1
        );
        let saved = f.repo().read_access_policy().unwrap();
        assert_eq!(saved["revision"], 2);
        assert_eq!(saved["extension"]["preserve"], true);
        let bytes = std::fs::read(&path).unwrap();
        assert!(f
            .repo()
            .set_registration_policy_revision("open", Some(1))
            .is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(bytes.last(), Some(&b'\n'));
        assert!(
            !std::fs::read_dir(path.parent().unwrap()).unwrap().any(|p| p
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tmp"))
        );
        std::fs::write(&path, br#"{"registration":"invalid"}"#).unwrap();
        assert!(f.repo().read_access_policy().is_err());
        assert!(f.repo().init_access_policy(None).is_err());
    }

    /// Statement reduction S2 item 2: the account and owner, then the agent row and the
    /// membership, are each read in one statement; every answer and refusal stays as it was.
    #[tokio::test]
    async fn live_access_keeps_every_answer_and_refusal_with_one_statement_per_database() {
        let f = Fixture::new().await;
        let repo = f.repo();
        assert!(repo
            .live_access("alice", "shared_default")
            .await
            .unwrap()
            .admitted());
        assert!(repo
            .live_access("admin", "shared_default")
            .await
            .unwrap()
            .admitted());
        // No account: refused first, as before.
        assert_eq!(
            repo.live_access("nobody", "shared_default")
                .await
                .unwrap_err()
                .to_string(),
            "Account not found"
        );
        f.add_guest_tier();
        // A guest without a membership is not admitted under Registered; neither a membership for
        // another agent nor another user's membership is taken for it.
        let bob = json!({"user_id":"bob","username":"bob","status":"active","role":"guest","tier_id":"anonymous","access_revision":1,"generation":"initial","is_approved":true});
        sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES('bob','bob',?)")
            .bind(f.codec.seal(&bob).unwrap())
            .execute(&f.accounts)
            .await
            .unwrap();
        let other =
            json!({"user_id":"bob","agent_id":"other","relationship":"member","revision":1});
        sqlx::query("INSERT INTO agent_memberships VALUES('bob','other',?)")
            .bind(f.codec.seal(&other).unwrap())
            .execute(&f.agent)
            .await
            .unwrap();
        let bob_access = repo.live_access("bob", "shared_default").await.unwrap();
        assert!(!bob_access.admitted());
        assert_eq!(bob_access.relationship, Relationship::Revoked);
        // An undecodable membership refuses.
        sqlx::query("INSERT INTO agent_memberships VALUES('bob','shared_default',x'00')")
            .execute(&f.agent)
            .await
            .unwrap();
        assert!(repo.live_access("bob", "shared_default").await.is_err());
        // A membership row naming someone else is a conflict, not an admission.
        let alice_row = json!({"user_id":"alice","agent_id":"shared_default","relationship":"member","revision":1});
        sqlx::query("UPDATE agent_memberships SET value=? WHERE user_id='bob' AND agent_id='shared_default'")
            .bind(f.codec.seal(&alice_row).unwrap())
            .execute(&f.agent)
            .await
            .unwrap();
        assert!(repo.live_access("bob", "shared_default").await.is_err());
        // The directory owner disagreeing with the agent record refuses.
        sqlx::query("UPDATE agent_directory SET owner_id='alice'")
            .execute(&f.app)
            .await
            .unwrap();
        assert!(repo.live_access("alice", "shared_default").await.is_err());
        // A missing directory row or agent row refuses.
        sqlx::query("DELETE FROM agent_directory")
            .execute(&f.app)
            .await
            .unwrap();
        assert!(repo.live_access("admin", "shared_default").await.is_err());
        sqlx::query("INSERT INTO agent_directory VALUES('shared_default','admin')")
            .execute(&f.app)
            .await
            .unwrap();
        assert!(repo
            .live_access("admin", "shared_default")
            .await
            .unwrap()
            .admitted());
        sqlx::query("DELETE FROM agents")
            .execute(&f.agent)
            .await
            .unwrap();
        assert!(repo.live_access("admin", "shared_default").await.is_err());
    }

    /// Statement reduction S2 item 2: a Repository answers only for its own agent and reads the
    /// membership from that agent's database. A member of one agent is not admitted by another.
    #[tokio::test]
    async fn live_access_reads_the_membership_of_its_own_agent_only() {
        let f = Fixture::new().await;
        let agent_b = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(f.root.path().join("agent_b.db"))
                    .create_if_missing(true),
            )
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TABLE agents(id TEXT PRIMARY KEY,status TEXT,metadata BLOB,revision INTEGER,updated_at INTEGER,accounts_id TEXT NOT NULL DEFAULT 'app_accounts');
            CREATE TABLE agent_memberships(user_id TEXT,agent_id TEXT,value BLOB,PRIMARY KEY(user_id,agent_id));
            CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB);").execute(&agent_b).await.unwrap();
        sqlx::query("INSERT INTO agent_directory VALUES('agent_b','admin')")
            .execute(&f.app)
            .await
            .unwrap();
        sqlx::query("INSERT INTO agents(id,status,metadata,revision,updated_at) VALUES('agent_b','active',?,1,0)")
            .bind(f.codec.seal(&json!({"owner_id":"admin"})).unwrap())
            .execute(&agent_b)
            .await
            .unwrap();
        f.add_guest_tier();
        // Both are guests: under Registered only a stored membership lets a guest in.
        let alice = json!({"user_id":"alice","username":"alice","status":"active","role":"guest","tier_id":"anonymous","access_revision":1,"generation":"initial","is_approved":true});
        sqlx::query("UPDATE user_accounts SET value=? WHERE user_id='alice'")
            .bind(f.codec.seal(&alice).unwrap())
            .execute(&f.accounts)
            .await
            .unwrap();
        let bob = json!({"user_id":"bob","username":"bob","status":"active","role":"guest","tier_id":"anonymous","access_revision":1,"generation":"initial","is_approved":true});
        sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES('bob','bob',?)")
            .bind(f.codec.seal(&bob).unwrap())
            .execute(&f.accounts)
            .await
            .unwrap();
        // bob is a member of agent_b only; alice of shared_default only (fixture).
        let member =
            json!({"user_id":"bob","agent_id":"agent_b","relationship":"member","revision":1});
        sqlx::query("INSERT INTO agent_memberships VALUES('bob','agent_b',?)")
            .bind(f.codec.seal(&member).unwrap())
            .execute(&agent_b)
            .await
            .unwrap();
        let a = f.repo();
        let b = Repository::new(
            f.root.path(),
            &f.app,
            &f.accounts,
            &agent_b,
            "agent_b",
            "admin",
            &f.codec,
        );
        assert!(a
            .live_access("alice", "shared_default")
            .await
            .unwrap()
            .admitted());
        assert!(!a
            .live_access("bob", "shared_default")
            .await
            .unwrap()
            .admitted());
        assert!(b.live_access("bob", "agent_b").await.unwrap().admitted());
        assert!(!b.live_access("alice", "agent_b").await.unwrap().admitted());
        // A Repository never answers for another agent's database.
        for (repo, agent) in [(&a, "agent_b"), (&b, "shared_default")] {
            assert_eq!(
                repo.live_access("bob", agent)
                    .await
                    .unwrap_err()
                    .to_string(),
                "Agent storage scope mismatch"
            );
        }
        // An invalid user or agent identity is refused before any read.
        for (user, agent) in [("Bob", "agent_b"), ("", "agent_b"), ("bob", "Agent B")] {
            assert_eq!(
                b.live_access(user, agent).await.unwrap_err().to_string(),
                "Invalid access identity"
            );
        }
    }

    /// #432: an agent whose owner is suspended, disabled or gone serves nobody else; a pending
    /// owner and a reactivated one do. The refusal is an ordinary Ok access, blocked.
    #[tokio::test]
    async fn a_restricted_owners_agent_serves_nobody_else() {
        let f = Fixture::new().await;
        let agent_c = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(f.root.path().join("agent_c.db"))
                    .create_if_missing(true),
            )
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TABLE agents(id TEXT PRIMARY KEY,status TEXT,metadata BLOB,revision INTEGER,updated_at INTEGER,accounts_id TEXT NOT NULL DEFAULT 'app_accounts');
            CREATE TABLE agent_memberships(user_id TEXT,agent_id TEXT,value BLOB,PRIMARY KEY(user_id,agent_id));
            CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB);").execute(&agent_c).await.unwrap();
        sqlx::query("INSERT INTO agent_directory VALUES('agent_c','owner_c')")
            .execute(&f.app)
            .await
            .unwrap();
        sqlx::query("INSERT INTO agents(id,status,metadata,revision,updated_at) VALUES('agent_c','active',?,1,0)")
            .bind(f.codec.seal(&json!({"owner_id":"owner_c"})).unwrap())
            .execute(&agent_c)
            .await
            .unwrap();
        let account = |id: &str, status: &str| {
            json!({"user_id":id,"username":id,"status":status,"role":"user","tier_id":"free",
                "access_revision":1,"generation":"initial","is_approved":true})
        };
        let put = |id: &'static str, status: &'static str| {
            let value = f.codec.seal(&account(id, status)).unwrap();
            let accounts = f.accounts.clone();
            async move {
                sqlx::query(
                    "INSERT OR REPLACE INTO user_accounts(user_id,username,value) VALUES(?,?,?)",
                )
                .bind(id)
                .bind(id)
                .bind(value)
                .execute(&accounts)
                .await
                .unwrap();
            }
        };
        put("member_c", "active").await;
        let member =
            json!({"user_id":"member_c","agent_id":"agent_c","relationship":"member","revision":1});
        sqlx::query("INSERT INTO agent_memberships VALUES('member_c','agent_c',?)")
            .bind(f.codec.seal(&member).unwrap())
            .execute(&agent_c)
            .await
            .unwrap();
        put("appointed_c", "active").await;
        let appointed = json!({"user_id":"appointed_c","agent_id":"agent_c","relationship":"member",
            "agent_administrator":true,"revision":1});
        sqlx::query("INSERT INTO agent_memberships VALUES('appointed_c','agent_c',?)")
            .bind(f.codec.seal(&appointed).unwrap())
            .execute(&agent_c)
            .await
            .unwrap();
        let repo = Repository::new(
            f.root.path(),
            &f.app,
            &f.accounts,
            &agent_c,
            "agent_c",
            "admin",
            &f.codec,
        );
        // A missing owner blocks.
        let missing = repo.live_access("member_c", "agent_c").await.unwrap();
        assert_eq!(
            missing.blocked,
            Some(crate::authority::AccessBlock::OwnerNotActive)
        );
        assert!(!missing.admitted());
        for (status, served) in [
            ("active", true),
            ("pending", true),
            ("suspended", false),
            ("disabled", false),
            ("active", true),
        ] {
            put("owner_c", status).await;
            let access = repo.live_access("member_c", "agent_c").await.unwrap();
            assert_eq!(access.admitted(), served, "owner {status}");
            assert_eq!(access.blocked.is_none(), served, "owner {status}");
            // The authority every "can_manage || admitted()" gate reads: an appointed agent
            // administrator and a member lose it with the owner; an installation administrator
            // who is neither owner nor operator never had it.
            let appointed = repo
                .agent_authority("appointed_c", "agent_c")
                .await
                .unwrap();
            assert_eq!(appointed["can_manage"], served, "appointed, owner {status}");
            assert_eq!(appointed["can_use"], served, "appointed, owner {status}");
            let member = repo.agent_authority("member_c", "agent_c").await.unwrap();
            assert_eq!(member["can_manage"], false);
            assert_eq!(member["can_use"], served, "member, owner {status}");
            let installation = repo.agent_authority("admin", "agent_c").await.unwrap();
            assert_eq!(installation["can_manage"], false);
            assert_eq!(installation["blocked"], !served);
            if !served {
                assert_eq!(access.relationship, Relationship::Revoked);
                assert!(!access.agent_enabled && !access.agent_administrator);
                assert_eq!(access.agent_limits.runs_at_once, Some(0));
                assert!(access.owner_tiers.is_empty() && !access.saved_approvals.enabled);
                // Readers that skip admitted() still get nothing: no level, no owner totals.
                assert_eq!(access.capability_level.id, "refused");
                assert_eq!(access.capability_level.runs_at_once, Some(0));
                assert_eq!(access.owner_totals().runs_at_once, Some(0));
            }
        }
    }

    #[tokio::test]
    async fn sqlite_membership_revocation_is_live_fenced_and_rolls_back_with_its_audit() {
        let f = Fixture::new().await;
        let repo = f.repo();
        let before = repo.live_access("alice", "shared_default").await.unwrap();
        assert!(before.admitted());
        let changed = repo
            .assign_agent_membership(
                "admin",
                "alice",
                "shared_default",
                Relationship::Revoked,
                false,
                1,
            )
            .await
            .unwrap();
        assert_eq!(changed["revision"], 2);
        let after = repo.live_access("alice", "shared_default").await.unwrap();
        assert!(!after.admitted());
        assert_ne!(before.context_fingerprint(), after.context_fingerprint());
        let account = repo.account_by_id("alice").await.unwrap().unwrap();
        assert_eq!(account["generation"], "initial");
        assert_eq!(account["access_revision"], 1);
        assert!(repo
            .assign_agent_membership(
                "admin",
                "alice",
                "shared_default",
                Relationship::Member,
                false,
                1
            )
            .await
            .is_err());
        sqlx::raw_sql("CREATE TRIGGER reject_access_receipt BEFORE INSERT ON docs WHEN NEW.key LIKE 'agent:shared_default:membership_audit:%' BEGIN SELECT RAISE(ABORT,'test late audit failure'); END;").execute(&f.agent).await.unwrap();
        assert!(repo
            .assign_agent_membership(
                "admin",
                "alice",
                "shared_default",
                Relationship::Member,
                false,
                2
            )
            .await
            .is_err());
        assert_eq!(
            repo.agent_membership("alice", "shared_default")
                .await
                .unwrap()
                .unwrap(),
            changed
        );
        assert_eq!(repo.account_by_id("alice").await.unwrap().unwrap(), account);
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM docs WHERE key LIKE 'agent:shared_default:membership_audit:%'",
        )
        .fetch_one(&f.agent)
        .await
        .unwrap();
        assert_eq!(count, 1);
        // The access history names who made the change, whom and what; the refused one is absent.
        let listed = repo.access_audit(50).await.unwrap();
        let listed: Vec<&Value> = listed
            .iter()
            .filter(|entry| entry["kind"] == "agent_membership_changed")
            .map(|entry| &entry["detail"])
            .collect();
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(listed[0]["actor_id"], "admin");
        assert_eq!(listed[0]["user_id"], "alice");
        assert_eq!(listed[0]["agent_id"], "shared_default");
        assert_eq!(listed[0]["relationship"], changed["relationship"]);
        let bytes: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM user_accounts WHERE user_id='alice'")
                .fetch_one(&f.accounts)
                .await
                .unwrap();
        assert!(serde_json::from_slice::<Value>(&bytes).is_err());
        assert!(repo.capability_levels("other_agent").await.is_err());
    }

    /// Outside access is saved per level and leaves the other levels alone; a level without it
    /// is stored as before the field existed, and a new level never starts with it.
    #[tokio::test]
    async fn outside_access_is_saved_per_level_and_never_starts_on() {
        let f = Fixture::new().await;
        let repo = f.repo();
        let levels = repo.capability_levels("shared_default").await.unwrap();
        let bytes = serde_json::to_string(&levels).unwrap();
        assert!(!bytes.contains("outside_access"));
        let old: crate::capabilities::CapabilityLevels = serde_json::from_str(&bytes).unwrap();
        assert_eq!(serde_json::to_string(&old).unwrap(), bytes);
        assert!(crate::capabilities::CapabilityLevel::refused()
            .outside_access
            .is_off());

        let mut visitor = levels.levels["visitor"].clone();
        visitor.outside_access.mcp_agent = true;
        repo.save_capability_level("shared_default", visitor.clone(), 0)
            .await
            .unwrap();
        let mut copied = visitor;
        copied.id = "copied".into();
        copied.name = "Copied".into();
        copied.revision = 1;
        repo.save_capability_level("shared_default", copied, 1)
            .await
            .unwrap();
        let saved = repo.capability_levels("shared_default").await.unwrap();
        for (id, open) in [
            ("operator", false),
            ("member", false),
            ("copied", false),
            ("visitor", true),
        ] {
            let ways = saved.effective(id).unwrap().outside_access;
            assert_eq!(
                (ways.mcp_agent, ways.a2a, ways.mcp_tools),
                (open, false, false),
                "{id}"
            );
        }
    }

    #[tokio::test]
    async fn sqlite_capability_policy_and_agent_receipt_commit_or_rollback_together() {
        let f = Fixture::new().await;
        let repo = f.repo();
        let before = repo.live_access("alice", "shared_default").await.unwrap();
        // Saves keep the ladder in order, so the level below is narrowed first.
        let mut below = repo
            .capability_levels("shared_default")
            .await
            .unwrap()
            .levels["visitor"]
            .clone();
        below
            .tool_permissions
            .insert("file_write".into(), Permission::Off);
        repo.save_capability_level("shared_default", below, 0)
            .await
            .unwrap();
        let mut level = before.capability_level.clone();
        level
            .tool_permissions
            .insert("file_write".into(), Permission::Off);
        let saved = repo
            .save_capability_level("shared_default", level, 1)
            .await
            .unwrap();
        assert_eq!(saved.revision, 2);
        let after = repo.live_access("alice", "shared_default").await.unwrap();
        assert_eq!(
            after.capability_level.tool_permission("file_write"),
            Permission::Off
        );
        assert_ne!(before.context_fingerprint(), after.context_fingerprint());
        let metadata: Vec<u8> =
            sqlx::query_scalar("SELECT metadata FROM agents WHERE id='shared_default'")
                .fetch_one(&f.agent)
                .await
                .unwrap();
        sqlx::raw_sql("CREATE TRIGGER reject_capability_receipt BEFORE INSERT ON docs BEGIN SELECT RAISE(ABORT,'test late receipt failure'); END;").execute(&f.agent).await.unwrap();
        assert!(repo
            .save_capability_level("shared_default", after.capability_level, 2)
            .await
            .is_err());
        let unchanged: Vec<u8> =
            sqlx::query_scalar("SELECT metadata FROM agents WHERE id='shared_default'")
                .fetch_one(&f.agent)
                .await
                .unwrap();
        assert_eq!(metadata, unchanged);
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM docs")
            .fetch_one(&f.agent)
            .await
            .unwrap();
        assert_eq!(count, 2);
    }

    #[tokio::test]
    async fn account_access_preserves_original_administrator_guest_identity_and_live_status() {
        let f = Fixture::new().await;
        let repo = f.repo();
        assert!(repo
            .update_account_access("admin", 1, AccountStatus::Suspended, "operator")
            .await
            .is_err());
        assert!(repo
            .update_account_access("guest_test", 1, AccountStatus::Active, "free")
            .await
            .is_err());
        assert!(crate::validate_self_administration(
            "admin",
            "admin",
            AccountStatus::Active,
            "free"
        )
        .is_err());
        let updated = repo
            .update_account_access("alice", 1, AccountStatus::Suspended, "free")
            .await
            .unwrap();
        assert_eq!(updated["access_revision"], 2);
        assert!(!repo
            .live_access("alice", "shared_default")
            .await
            .unwrap()
            .admitted());
        assert!(repo
            .update_account_access("alice", 1, AccountStatus::Active, "free")
            .await
            .is_err());
        assert_eq!(
            repo.access_audit(20)
                .await
                .unwrap()
                .iter()
                .filter(|v| v["kind"] == "account_access_changed")
                .count(),
            1
        );
        assert!(
            crate::require_administrator(&repo.account_by_id("admin").await.unwrap().unwrap())
                .is_ok()
        );
    }

    #[tokio::test]
    async fn the_audit_list_mixes_both_databases_by_time() {
        let f = Fixture::new().await;
        let repo = f.repo();
        let written = |pool: SqlitePool, kind: &'static str, at: Option<i64>| {
            let sealed = f.codec.seal(&json!({"at":at})).unwrap();
            async move {
                let seq: i64 = sqlx::query_scalar(
                    "INSERT INTO events(session_id,kind,payload) VALUES('',?,?) RETURNING seq",
                )
                .bind(kind)
                .bind(sealed)
                .fetch_one(&pool)
                .await
                .unwrap();
                // The trigger gave it a time of its own; the test sets a known one.
                let own: Option<i64> = sqlx::query_scalar("SELECT at FROM events WHERE seq=?")
                    .bind(seq)
                    .fetch_one(&pool)
                    .await
                    .unwrap();
                assert!(own.is_some_and(|own| own > 1_700_000_000_000), "{kind}");
                sqlx::query("UPDATE events SET at=? WHERE seq=?")
                    .bind(at)
                    .bind(seq)
                    .execute(&pool)
                    .await
                    .unwrap();
            }
        };
        written(f.accounts.clone(), "account_created", None).await;
        for at in [10, 40] {
            written(f.accounts.clone(), "tier_changed", Some(at)).await;
        }
        for at in [20, 30, 50] {
            written(f.app.clone(), "agent_status_changed", Some(at)).await;
        }
        let times = |list: Vec<Value>| -> Vec<Value> {
            list.iter()
                .map(|event| event["detail"]["at"].clone())
                .collect()
        };
        let all = times(repo.access_audit(20).await.unwrap());
        assert_eq!(json!(all), json!([50, 40, 30, 20, 10, null]));
        let newest = times(repo.access_audit(2).await.unwrap());
        assert_eq!(json!(newest), json!([50, 40]));
        // Equal times, and even equal numbers in the two databases: always the same order.
        written(f.accounts.clone(), "tier_changed", Some(60)).await;
        written(f.app.clone(), "agent_status_changed", Some(60)).await;
        for _ in 0..3 {
            let list = repo.access_audit(3).await.unwrap();
            let kinds: Vec<&str> = list.iter().map(|e| e["kind"].as_str().unwrap()).collect();
            assert_eq!(list[0]["seq"], list[1]["seq"]);
            assert_eq!(
                kinds,
                [
                    "tier_changed",
                    "agent_status_changed",
                    "agent_status_changed"
                ]
            );
        }
    }

    #[tokio::test]
    async fn a_kind_of_event_added_later_gets_its_time_too() {
        let f = Fixture::new().await;
        let repo = f.repo();
        sqlx::raw_sql(
            "DROP TRIGGER events_time_other;
            CREATE TRIGGER events_time_other AFTER INSERT ON events
            WHEN NEW.session_id='' AND NEW.kind IN ('agent_status_changed') BEGIN
            UPDATE events SET at=1 WHERE seq=NEW.seq; END;",
        )
        .execute(&f.app)
        .await
        .unwrap();
        for _ in 0..2 {
            repo.keep_audit_times().await.unwrap();
        }
        repo.note_client_person(&json!({"user_id":"ana"}))
            .await
            .unwrap();
        let at: Option<i64> =
            sqlx::query_scalar("SELECT at FROM events WHERE kind='client_person_changed'")
                .fetch_one(&f.app)
                .await
                .unwrap();
        assert!(at.is_some_and(|at| at > 1));
        let list = repo.access_audit(1).await.unwrap();
        assert_eq!(list[0]["detail"]["user_id"], "ana");
    }

    /// The audit list reads each kind from the database that holds it.
    #[test]
    fn the_audit_list_agrees_with_the_one_list_of_account_events() {
        let known = webagent_accounts::account_database::EVENT_KINDS;
        for (list, of_accounts) in [
            (crate::repository::ACCOUNT_EVENTS, true),
            (crate::repository::OTHER_EVENTS, false),
        ] {
            for kind in list.split(',').map(|kind| kind.trim_matches('\'')) {
                assert_eq!(known.contains(&kind), of_accounts, "{kind}");
            }
        }
    }

    /// Not found and could not look are different answers: an account database that cannot be
    /// read refuses with an error, also where a missing owner would only close the agent.
    #[tokio::test]
    async fn unreadable_accounts_are_an_error_and_never_a_missing_account() {
        let f = Fixture::new().await;
        let repo = f.repo();
        assert_eq!(repo.account_by_id("nobody").await.unwrap(), None);
        sqlx::query("ALTER TABLE user_accounts RENAME TO out_of_reach")
            .execute(&f.accounts)
            .await
            .unwrap();
        assert!(repo.account_by_id("alice").await.is_err());
        assert!(repo.owner_catalog("alice").await.is_err());
        assert!(repo.tier_user_ids("free").await.is_err());
        let refused = repo.live_access("alice", "shared_default").await;
        let text = refused.err().unwrap().to_string();
        assert!(!text.contains("Account not found"), "{text}");
    }

    fn account(id: &str, status: &str, role: &str, tier: &str) -> Value {
        json!({"user_id":id,"username":id,"status":status,"role":role,"tier_id":tier,
            "access_revision":2,"generation":"changed","is_approved":true})
    }
    /// Saves an account's record as another process would, during an access check.
    fn save(f: &Fixture, account: Value) -> Change {
        let (pool, sealed) = (f.accounts.clone(), f.codec.seal(&account).unwrap());
        Box::pin(async move {
            sqlx::query("UPDATE user_accounts SET value=? WHERE user_id=?")
                .bind(sealed)
                .bind(account["user_id"].as_str().unwrap())
                .execute(&pool)
                .await
                .unwrap();
        })
    }
    /// Deletes an account and makes it again under the same id.
    fn make_again(f: &Fixture, account: Value) -> Change {
        let (pool, sealed) = (f.accounts.clone(), f.codec.seal(&account).unwrap());
        Box::pin(async move {
            let id = account["user_id"].as_str().unwrap();
            sqlx::query("DELETE FROM user_accounts WHERE user_id=?")
                .bind(id)
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES(?1,?1,?2)")
                .bind(id)
                .bind(sealed)
                .execute(&pool)
                .await
                .unwrap();
        })
    }
    /// Saves Alice's membership of the agent.
    fn membership(f: &Fixture, relationship: &str, origin: &str, revision: u64) -> Change {
        let value = json!({"user_id":"alice","agent_id":"shared_default",
            "relationship":relationship,"origin":origin,"revision":revision});
        let (pool, sealed) = (f.agent.clone(), f.codec.seal(&value).unwrap());
        Box::pin(async move {
            sqlx::query("UPDATE agent_memberships SET value=? WHERE user_id='alice'")
                .bind(sealed)
                .execute(&pool)
                .await
                .unwrap();
        })
    }
    /// Saves what the default agent's own record says.
    fn agent_record(f: &Fixture, metadata: Value) -> Change {
        let (pool, sealed) = (f.agent.clone(), f.codec.seal(&metadata).unwrap());
        Box::pin(async move {
            sqlx::query("UPDATE agents SET metadata=?,revision=revision+1")
                .bind(sealed)
                .execute(&pool)
                .await
                .unwrap();
        })
    }
    fn one_after_the_other(first: Change, second: Change) -> Change {
        Box::pin(async move {
            first.await;
            second.await;
        })
    }
    /// Runs `check` while the changes are made, each after its read; every one must be made.
    async fn during<T>(
        changes: Vec<(Read, Change)>,
        check: impl std::future::Future<Output = T>,
    ) -> T {
        CHANGES
            .scope(std::cell::RefCell::new(changes), async {
                let answer = check.await;
                CHANGES.with(|left| assert!(left.borrow().is_empty(), "a change was not made"));
                answer
            })
            .await
    }
    /// With `kept`, the next check starts from the last look of an earlier one, else from none.
    /// A look kept by an even earlier check stays as it is, older than what was saved since.
    async fn before_check(f: &Fixture, user: &str, kept: bool) {
        if !kept {
            account_looks::forget(&f.accounts);
        } else if !account_looks::is_kept(&f.accounts, user, Some("admin")) {
            f.repo().live_access(user, "shared_default").await.unwrap();
            assert!(account_looks::is_kept(&f.accounts, user, Some("admin")));
        }
    }
    async fn alice_with(
        f: &Fixture,
        kept: bool,
        changes: Vec<(Read, Change)>,
    ) -> Result<crate::authority::LiveAccess> {
        before_check(f, "alice", kept).await;
        let repo = f.repo();
        during(changes, repo.live_access("alice", "shared_default")).await
    }

    #[tokio::test]
    async fn a_change_during_one_access_check_never_leaves_an_older_right() {
        for kept in [false, true] {
            a_change_during_one_access_check_never_leaves_an_older_right_with(kept).await;
        }
    }
    async fn a_change_during_one_access_check_never_leaves_an_older_right_with(kept: bool) {
        for read in [Read::Application, Read::Accounts, Read::Agent] {
            // Without a change Alice is let in; then each change is made after `read`.
            let f = Fixture::new().await;
            assert!(alice_with(&f, kept, vec![]).await.unwrap().admitted());
            let suspended = save(&f, account("alice", "suspended", "user", "free"));
            let access = alice_with(&f, kept, vec![(read, suspended)]).await.unwrap();
            assert!(!access.admitted(), "suspended after {read:?}");

            let f = Fixture::new().await;
            let owner = save(
                &f,
                account("admin", "suspended", "administrator", "administrator"),
            );
            let access = alice_with(&f, kept, vec![(read, owner)]).await.unwrap();
            assert!(!access.admitted(), "owner suspended after {read:?}");

            let f = Fixture::new().await;
            save(
                &f,
                account("alice", "active", "administrator", "administrator"),
            )
            .await;
            let before = alice_with(&f, kept, vec![]).await.unwrap();
            assert!(before.principal.administrator());
            let lower = save(&f, account("alice", "active", "user", "free"));
            let access = alice_with(&f, kept, vec![(read, lower)]).await.unwrap();
            assert!(!access.principal.administrator(), "lowered after {read:?}");
            assert_eq!(access.tier.id, "free", "lowered after {read:?}");

            // The same id, made again: the new account's rights, not the deleted one's.
            let f = Fixture::new().await;
            save(
                &f,
                account("alice", "active", "administrator", "administrator"),
            )
            .await;
            let again = make_again(&f, account("alice", "active", "user", "free"));
            let access = alice_with(&f, kept, vec![(read, again)]).await.unwrap();
            assert!(!access.principal.administrator(), "made again: {read:?}");
        }
    }

    #[tokio::test]
    async fn access_is_never_granted_from_an_older_account_and_a_newer_membership() {
        for kept in [false, true] {
            access_is_never_granted_from_an_older_account_and_a_newer_membership_with(kept).await;
        }
    }
    async fn access_is_never_granted_from_an_older_account_and_a_newer_membership_with(kept: bool) {
        // Alice is blocked from the agent. She is suspended first and only then added again:
        // at no moment could she use the agent. The older account (active) with the newer
        // membership (member) would let her in.
        let f = Fixture::new().await;
        membership(&f, "revoked", "blocked", 2).await;
        assert!(!alice_with(&f, kept, vec![]).await.unwrap().admitted());
        let suspended = save(&f, account("alice", "suspended", "user", "free"));
        let added = membership(&f, "member", "explicit", 3);
        let both = one_after_the_other(suspended, added);
        let access = alice_with(&f, kept, vec![(Read::Accounts, both)])
            .await
            .unwrap();
        assert!(!access.admitted());

        // The other way round: she is a member and suspended, is blocked, and only then made
        // active. The older membership with the newer account would let her in.
        let f = Fixture::new().await;
        save(&f, account("alice", "suspended", "user", "free")).await;
        let removed = membership(&f, "revoked", "blocked", 2);
        let active = save(&f, account("alice", "active", "user", "free"));
        let both = one_after_the_other(removed, active);
        let access = alice_with(&f, kept, vec![(Read::Agent, both)])
            .await
            .unwrap();
        assert!(!access.admitted());
    }

    #[tokio::test]
    async fn managing_an_agent_is_never_granted_from_a_mix() {
        for kept in [false, true] {
            managing_an_agent_is_never_granted_from_a_mix_with(kept).await;
        }
    }
    async fn managing_an_agent_is_never_granted_from_a_mix_with(kept: bool) {
        let manager = |f: &Fixture, administrator: bool, revision: u64| {
            let value = json!({"user_id":"alice","agent_id":"shared_default","revision":revision,
                "relationship":"member","origin":"explicit","agent_administrator":administrator});
            let (pool, sealed) = (f.agent.clone(), f.codec.seal(&value).unwrap());
            let change: Change = Box::pin(async move {
                sqlx::query("UPDATE agent_memberships SET value=? WHERE user_id='alice'")
                    .bind(sealed)
                    .execute(&pool)
                    .await
                    .unwrap();
            });
            change
        };
        // Suspended first, only then made agent administrator.
        let f = Fixture::new().await;
        let both = one_after_the_other(
            save(&f, account("alice", "suspended", "user", "free")),
            manager(&f, true, 2),
        );
        before_check(&f, "alice", kept).await;
        let repo = f.repo();
        let check = repo.agent_authority("alice", "shared_default");
        let answer = during(vec![(Read::Accounts, both)], check).await.unwrap();
        assert_eq!(answer["agent_administrator"], true, "the newer membership");
        assert_eq!(answer["can_manage"], false);
        assert_eq!(answer["can_use"], false);

        // No longer agent administrator first, only then active again.
        let f = Fixture::new().await;
        manager(&f, true, 2).await;
        save(&f, account("alice", "suspended", "user", "free")).await;
        let both = one_after_the_other(
            manager(&f, false, 3),
            save(&f, account("alice", "active", "user", "free")),
        );
        before_check(&f, "alice", kept).await;
        let repo = f.repo();
        let check = repo.agent_authority("alice", "shared_default");
        let answer = during(vec![(Read::Agent, both)], check).await.unwrap();
        assert_eq!(answer["can_manage"], false);
        assert_eq!(answer["can_use"], true, "an active member again");

        // The owner's account counts in the same way, after every read.
        for read in [Read::Application, Read::Accounts, Read::Agent] {
            let f = Fixture::new().await;
            manager(&f, true, 2).await;
            let owner = save(
                &f,
                account("admin", "suspended", "administrator", "administrator"),
            );
            let repo = f.repo();
            before_check(&f, "alice", kept).await;
            let check = repo.agent_authority("alice", "shared_default");
            let answer = during(vec![(read, owner)], check).await.unwrap();
            assert_eq!(answer["blocked"], true, "after {read:?}");
            assert_eq!(answer["can_manage"], false, "after {read:?}");
        }

        // And it ends after three disturbed rounds.
        let f = Fixture::new().await;
        let changes = (0..3 + u8::from(kept))
            .map(|_| {
                let again = save(&f, account("alice", "active", "user", "free"));
                (Read::Agent, again)
            })
            .collect();
        before_check(&f, "alice", kept).await;
        let repo = f.repo();
        let check = repo.agent_authority("alice", "shared_default");
        assert!(during(changes, check).await.is_err());
    }

    #[tokio::test]
    async fn a_membership_is_never_resolved_from_a_removed_account() {
        for kept in [false, true] {
            a_membership_is_never_resolved_from_a_removed_account_with(kept).await;
        }
    }
    async fn a_membership_is_never_resolved_from_a_removed_account_with(kept: bool) {
        // Alice is a visitor of an agent that takes none. Her account is removed first, only
        // then does the agent take visitors: the older account would make her one.
        let f = Fixture::new().await;
        f.add_guest_tier();
        save(
            &f,
            account("alice", "active", "guest", crate::ANONYMOUS_TIER),
        )
        .await;
        sqlx::query("DELETE FROM agent_memberships WHERE user_id='alice'")
            .execute(&f.agent)
            .await
            .unwrap();
        let repo = f.repo();
        let resolve = || repo.resolved_membership("alice", "shared_default");
        assert_eq!(resolve().await.unwrap(), None);
        assert!(account_looks::is_kept(&f.accounts, "alice", None));
        if !kept {
            account_looks::forget(&f.accounts);
        }
        let open = json!({"owner_id":"admin","member_access":{"visitor_access":true}});
        let accounts = f.accounts.clone();
        let removed: Change = Box::pin(async move {
            sqlx::query("DELETE FROM user_accounts WHERE user_id='alice'")
                .execute(&accounts)
                .await
                .unwrap();
        });
        let both = one_after_the_other(removed, agent_record(&f, open));
        let answer = during(vec![(Read::Accounts, both)], resolve()).await;
        assert_eq!(answer.unwrap(), None);
        // With her account she is one now, so the change above was the deciding one.
        let guest = account("alice", "active", "guest", crate::ANONYMOUS_TIER);
        make_again(&f, guest).await;
        assert_eq!(resolve().await.unwrap().unwrap()["origin"], "visitor");
    }

    #[tokio::test]
    async fn an_owner_change_during_a_check_leaves_the_old_owner_nothing() {
        for kept in [false, true] {
            an_owner_change_during_a_check_leaves_the_old_owner_nothing_with(kept).await;
        }
    }
    async fn an_owner_change_during_a_check_leaves_the_old_owner_nothing_with(kept: bool) {
        // The agent goes from the administrator to Alice while the administrator's access is
        // checked: the directory's older owner and the agent's newer one never agree.
        for read in [Read::Application, Read::Accounts] {
            for managing in [false, true] {
                let f = Fixture::new().await;
                let app = f.app.clone();
                let directory: Change = Box::pin(async move {
                    sqlx::query("UPDATE agent_directory SET owner_id='alice'")
                        .execute(&app)
                        .await
                        .unwrap();
                });
                let moved =
                    one_after_the_other(directory, agent_record(&f, json!({"owner_id":"alice"})));
                before_check(&f, "admin", kept).await;
                let repo = f.repo();
                let refused = if managing {
                    let check = repo.agent_authority("admin", "shared_default");
                    during(vec![(read, moved)], check).await.err()
                } else {
                    let check = repo.live_access("admin", "shared_default");
                    during(vec![(read, moved)], check).await.err()
                };
                let refused = refused.unwrap().to_string();
                assert!(refused.contains("owner conflict"), "{read:?}: {refused}");
            }
        }
    }

    #[tokio::test]
    async fn an_account_that_keeps_changing_grants_nothing() {
        for kept in [false, true] {
            an_account_that_keeps_changing_grants_nothing_with(kept).await;
        }
    }
    async fn an_account_that_keeps_changing_grants_nothing_with(kept: bool) {
        let f = Fixture::new().await;
        let change = |_| {
            (
                Read::Agent,
                save(&f, account("alice", "active", "user", "free")),
            )
        };
        // Two changed rounds are repeated; a third is refused with an error. A difference to a
        // look of an earlier check comes on top, once.
        let more = u8::from(kept);
        let two = (0..2 + more).map(change).collect();
        assert!(alice_with(&f, kept, two).await.unwrap().admitted());
        let three = (0..3 + more).map(change).collect();
        let error = alice_with(&f, kept, three).await.err().unwrap().to_string();
        assert!(error.contains("kept changing"), "{error}");
    }

    #[tokio::test]
    async fn a_kept_look_never_hides_a_change_between_two_checks() {
        // The change comes long after the look was kept and before the next check begins.
        let f = Fixture::new().await;
        let repo = f.repo();
        let check = || repo.live_access("alice", "shared_default");
        assert!(check().await.unwrap().admitted());
        assert!(account_looks::is_kept(&f.accounts, "alice", Some("admin")));
        save(&f, account("alice", "suspended", "user", "free")).await;
        assert!(!check().await.unwrap().admitted());
        save(&f, account("alice", "active", "user", "free")).await;
        assert!(check().await.unwrap().admitted());
        save(
            &f,
            account("admin", "disabled", "administrator", "administrator"),
        )
        .await;
        assert!(!check().await.unwrap().admitted());
        // Removed: refused, and no look is kept of an account that is not there.
        sqlx::query("DELETE FROM user_accounts WHERE user_id='alice'")
            .execute(&f.accounts)
            .await
            .unwrap();
        assert!(check().await.is_err());
        assert!(!account_looks::is_kept(&f.accounts, "alice", Some("admin")));
        // Made again with the same id and the same values: other bytes, and its own rights.
        make_again(&f, account("alice", "active", "user", "free")).await;
        assert!(!check().await.unwrap().admitted(), "the owner is disabled");
    }

    #[tokio::test]
    async fn a_kept_look_never_refuses_what_is_right_now() {
        // A visitor becomes a registered user under the same id, then registration closes.
        let f = Fixture::new().await;
        f.add_guest_tier();
        let repo = f.repo();
        let check = || repo.live_access("alice", "shared_default");
        save(
            &f,
            account("alice", "active", "guest", crate::ANONYMOUS_TIER),
        )
        .await;
        assert_eq!(check().await.unwrap().principal.role, crate::Role::Guest);
        assert!(account_looks::is_kept(&f.accounts, "alice", Some("admin")));
        save(&f, account("alice", "active", "user", "free")).await;
        let mut policy = repo.read_access_policy().unwrap();
        policy["registration"] = json!("restricted");
        repo.write_access_policy(&policy).unwrap();
        assert!(check().await.unwrap().admitted());

        // A record nobody can use, kept and then repaired: its tier does not exist, or it cannot
        // be opened.
        let pair = ("alice", Some("admin"));
        let tier = f.codec.seal(&account("alice", "active", "user", "none"));
        for damaged in [tier.unwrap(), vec![7; 64]] {
            sqlx::query("UPDATE user_accounts SET value=? WHERE user_id='alice'")
                .bind(&damaged)
                .execute(&f.accounts)
                .await
                .unwrap();
            assert!(check().await.is_err());
            assert!(account_looks::is_kept(&f.accounts, pair.0, pair.1));
            save(&f, account("alice", "active", "user", "free")).await;
            assert!(check().await.unwrap().admitted());
        }
    }

    #[tokio::test]
    async fn a_later_round_starts_from_its_own_reading() {
        // Two changes disturb two rounds. Before each next round a slower check stores the look
        // it took before both changes; that must not count as a third change.
        let f = Fixture::new().await;
        account_looks::forget(&f.accounts);
        let old = f
            .repo()
            .accounts()
            .stored_accounts("alice", Some("admin"))
            .await
            .unwrap();
        let slower = || -> Change {
            let (accounts, old) = (f.accounts.clone(), old.clone());
            Box::pin(async move {
                account_looks::keep(&accounts, "alice", Some("admin"), &old);
            })
        };
        let changed = || save(&f, account("alice", "active", "user", "free"));
        let nothing: Change = Box::pin(async {});
        let changes = vec![
            (Read::Application, nothing),
            (Read::Agent, changed()),
            (Read::Application, slower()),
            (Read::Agent, changed()),
            (Read::Application, slower()),
        ];
        assert!(alice_with(&f, false, changes).await.unwrap().admitted());
    }

    #[tokio::test]
    async fn a_kept_look_is_no_answer_when_the_accounts_cannot_be_read() {
        let f = Fixture::new().await;
        let repo = f.repo();
        assert!(repo.live_access("alice", "shared_default").await.is_ok());
        sqlx::query("ALTER TABLE user_accounts RENAME TO out_of_reach")
            .execute(&f.accounts)
            .await
            .unwrap();
        assert!(repo.live_access("alice", "shared_default").await.is_err());
        assert!(repo
            .agent_authority("alice", "shared_default")
            .await
            .is_err());
    }

    #[tokio::test]
    async fn only_sealed_records_of_accounts_that_exist_are_kept() {
        let f = Fixture::new().await;
        let sealed = || Some(f.codec.seal(&json!({"user_id":"alice"})).unwrap());
        let look = |caller, owner| webagent_accounts::StoredAccounts { caller, owner };
        for (caller, owner) in [
            (None, sealed()),
            (sealed(), None),
            (Some(b"{}".to_vec()), sealed()),
            (sealed(), Some(Vec::new())),
        ] {
            account_looks::keep(&f.accounts, "alice", Some("bob"), &look(sealed(), sealed()));
            assert!(account_looks::is_kept(&f.accounts, "alice", Some("bob")));
            account_looks::keep(&f.accounts, "alice", Some("bob"), &look(caller, owner));
            assert!(!account_looks::is_kept(&f.accounts, "alice", Some("bob")));
        }
        // A pair with an owner and one without are different pairs.
        account_looks::keep(&f.accounts, "alice", None, &look(sealed(), None));
        assert!(account_looks::is_kept(&f.accounts, "alice", None));
        assert!(!account_looks::is_kept(&f.accounts, "alice", Some("bob")));
    }

    #[test]
    fn credential_binding_rejects_foreign_revoked_and_changed_credentials() {
        let requirement = json!({"kind":"credential_owner","credential_kind":"search"});
        let run = json!({"id":"run","session_id":"session","requester_user_id":"alice","pending":{"access_revision":{"account":2}}});
        let credential = json!({"owner_user_id":"alice","version":1});
        let args = json!({"owner_user_id":"admin","query":"example"});
        let binding = crate::credential_authorization::binding(
            &run,
            "admin",
            "search",
            &args,
            &requirement,
            &credential,
        )
        .unwrap();
        assert_eq!(binding["owner_user_id"], "alice");
        assert_eq!(binding["credential_ref"], "tool_credential:alice:search");
        assert!(crate::credential_authorization::binding(
            &run,
            "admin",
            "search",
            &args,
            &requirement,
            &json!({"owner_user_id":"admin","version":1})
        )
        .is_err());
        assert!(crate::credential_authorization::binding(
            &run,
            "admin",
            "search",
            &args,
            &requirement,
            &json!({"owner_user_id":"alice","version":1,"revoked":true})
        )
        .is_err());
        let changed = crate::credential_authorization::binding(
            &run,
            "admin",
            "search",
            &args,
            &requirement,
            &json!({"owner_user_id":"alice","version":2}),
        )
        .unwrap();
        assert_ne!(binding, changed);
    }
    #[tokio::test]
    async fn tier_migration_renames_old_tiers_and_derives_roles_once() {
        let f = Fixture::new().await;
        let repo = f.repo();
        for (id, role, tier) in [
            ("old_admin", "user", "operator"),
            ("old_basic", "administrator", "basic"),
            ("old_guest", "guest", "free"),
        ] {
            let value = json!({"user_id":id,"username":id,"status":"active","role":role,
                "tier_id":tier,"access_revision":3,"generation":"initial","is_approved":true});
            sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES(?,?,?)")
                .bind(id)
                .bind(id)
                .bind(f.codec.seal(&value).unwrap())
                .execute(&f.accounts)
                .await
                .unwrap();
            sqlx::query("INSERT INTO user_profiles VALUES(?,?)")
                .bind(id)
                .bind(f.codec.seal(&json!({"is_admin":false})).unwrap())
                .execute(&f.accounts)
                .await
                .unwrap();
        }
        repo.migrate_tiers_v2().await.unwrap();
        for (id, role, tier) in [
            ("old_admin", "administrator", "administrator"),
            ("old_basic", "user", "free"),
            ("old_guest", "guest", "anonymous"),
            ("alice", "user", "free"),
        ] {
            let account = repo.account_by_id(id).await.unwrap().unwrap();
            assert_eq!(
                (account["role"].as_str(), account["tier_id"].as_str()),
                (Some(role), Some(tier)),
                "{id}"
            );
        }
        let moved =
            repo.account_by_id("old_admin").await.unwrap().unwrap()["access_revision"].clone();
        assert_eq!(moved, 4);
        // A second run changes nothing.
        repo.migrate_tiers_v2().await.unwrap();
        assert_eq!(
            repo.account_by_id("old_admin").await.unwrap().unwrap()["access_revision"],
            moved
        );
    }
    /// #743: with another writer busy, each step waits for it instead of failing at once with
    /// "database is locked".
    #[tokio::test]
    async fn start_and_level_saves_wait_for_another_writer() {
        let f = Fixture::new().await;
        sqlx::query("PRAGMA journal_mode=WAL")
            .execute(&f.app)
            .await
            .unwrap();
        let other = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(SqliteConnectOptions::new().filename(f.root.path().join("app.db")))
            .await
            .unwrap();
        let repo = f.repo();
        for step in ["access", "tiers", "level"] {
            let mut busy = other.begin_with("BEGIN IMMEDIATE").await.unwrap();
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,x'00')")
                .bind(step)
                .execute(&mut *busy)
                .await
                .unwrap();
            let release = async {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                busy.commit().await.unwrap();
            };
            let work = async {
                match step {
                    "access" => repo.migrate_access_v1().await,
                    "tiers" => repo.migrate_tiers_v2().await,
                    _ => {
                        let tiers = repo.entitlement_tiers().await.unwrap();
                        let free = tiers.into_iter().find(|tier| tier.id == "free").unwrap();
                        let revision = free.revision;
                        repo.save_entitlement_tier(free, revision).await.map(|_| ())
                    }
                }
            };
            let (done, ()) = tokio::join!(work, release);
            done.unwrap_or_else(|error| panic!("{step}: {error:#}"));
        }
        // Each step did write.
        let marker: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM docs WHERE key='storage:access_v1'")
                .fetch_one(&f.app)
                .await
                .unwrap();
        assert_eq!(marker, 1);
        let guest = repo.account_by_id("guest_test").await.unwrap().unwrap();
        assert_eq!(guest["tier_id"], "anonymous");
        let alice = repo.account_by_id("alice").await.unwrap().unwrap();
        assert_eq!(alice["access_revision"], 2);
    }
    #[tokio::test]
    async fn legacy_access_migration_repeats_after_a_stop_and_preserves_credentials() {
        let f = Fixture::new().await;
        let repo = f.repo();
        let mut legacy = repo.account_by_id("admin").await.unwrap().unwrap();
        legacy.as_object_mut().unwrap().remove("status");
        legacy.as_object_mut().unwrap().remove("role");
        legacy.as_object_mut().unwrap().remove("tier_id");
        legacy.as_object_mut().unwrap().remove("access_revision");
        legacy["password_hash"] = json!("original-credential");
        let bytes = f.codec.seal(&legacy).unwrap();
        sqlx::query("UPDATE user_accounts SET value=? WHERE user_id='admin'")
            .bind(&bytes)
            .execute(&f.accounts)
            .await
            .unwrap();
        sqlx::query("DELETE FROM agent_memberships WHERE user_id='admin'")
            .execute(&f.agent)
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TRIGGER reject_migration_marker BEFORE INSERT ON docs BEGIN SELECT RAISE(ABORT,'test late marker failure'); END;").execute(&f.app).await.unwrap();
        assert!(repo.migrate_access_v1().await.is_err());
        // The account is written first and on its own; its app.db half left nothing behind.
        let half: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM agent_memberships WHERE user_id='admin'")
                .fetch_one(&f.app)
                .await
                .unwrap();
        assert_eq!(half, 0);
        assert_eq!(
            repo.account_by_id("admin").await.unwrap().unwrap()["status"],
            "active"
        );
        assert!(repo
            .agent_membership("admin", "shared_default")
            .await
            .unwrap()
            .is_none());
        sqlx::query("DROP TRIGGER reject_migration_marker")
            .execute(&f.app)
            .await
            .unwrap();
        repo.migrate_access_v1().await.unwrap();
        let account = repo.account_by_id("admin").await.unwrap().unwrap();
        assert!(account.get("password_hash").is_none());
        assert_eq!(account["generation"], "initial");
        assert_eq!(account["status"], "active");
        assert_eq!(account["role"], "administrator");
        assert_eq!(account["tier_id"], "administrator");
        let legacy:Vec<u8>=sqlx::query_scalar("SELECT value FROM agent_memberships WHERE user_id='admin' AND agent_id='shared_default'").fetch_one(&f.app).await.unwrap();
        assert_eq!(f.codec.unseal(&legacy).unwrap()["relationship"], "owner");
        assert!(repo
            .agent_membership("admin", "shared_default")
            .await
            .unwrap()
            .is_none());
        let stable: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM user_accounts WHERE user_id='admin'")
                .fetch_one(&f.accounts)
                .await
                .unwrap();
        repo.migrate_access_v1().await.unwrap();
        let after: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM user_accounts WHERE user_id='admin'")
                .fetch_one(&f.accounts)
                .await
                .unwrap();
        assert_eq!(stable, after);
        let markers: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM docs WHERE key='storage:access_v1'")
                .fetch_one(&f.app)
                .await
                .unwrap();
        assert_eq!(markers, 1);
    }
    /// A stop after the first administrator was created and before the membership was added.
    #[tokio::test]
    async fn a_missing_administrator_membership_is_added_at_the_next_start() {
        let f = Fixture::new().await;
        let repo = f.repo();
        repo.migrate_access_v1().await.unwrap();
        let count = || async {
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM agent_memberships WHERE user_id='admin'",
            )
            .fetch_one(&f.app)
            .await
            .unwrap()
        };
        assert_eq!(count().await, 1);
        sqlx::query("DELETE FROM agent_memberships")
            .execute(&f.app)
            .await
            .unwrap();
        repo.migrate_access_v1().await.unwrap();
        assert_eq!(count().await, 1);
    }
    #[tokio::test]
    async fn legacy_memberships_lose_their_reference_to_the_account_table() {
        let f = Fixture::new().await;
        let repo = f.repo();
        // The old layout: the accounts beside the memberships, in the application database.
        sqlx::raw_sql("PRAGMA foreign_keys=ON; DROP TABLE agent_memberships;
            CREATE TABLE user_accounts(user_id TEXT PRIMARY KEY);
            INSERT INTO user_accounts VALUES('admin'),('alice');
            CREATE TABLE agent_memberships(user_id TEXT NOT NULL REFERENCES user_accounts(user_id),agent_id TEXT NOT NULL,value BLOB NOT NULL,PRIMARY KEY(user_id,agent_id));
            INSERT INTO agent_memberships VALUES('admin','shared_default',x'01'),('alice','agent_b',x'02');")
            .execute(&f.app).await.unwrap();
        for _ in 0..2 {
            repo.initialize_authorization_tables().await.unwrap();
            let rows: Vec<(String, String, Vec<u8>)> = sqlx::query_as(
                "SELECT user_id,agent_id,value FROM agent_memberships ORDER BY user_id",
            )
            .fetch_all(&f.app)
            .await
            .unwrap();
            assert_eq!(
                rows,
                [
                    ("admin".into(), "shared_default".into(), vec![1]),
                    ("alice".into(), "agent_b".into(), vec![2]),
                ]
            );
        }
        // A row for somebody the table beside it does not hold.
        sqlx::query("INSERT INTO agent_memberships VALUES('elsewhere','agent_b',x'03')")
            .execute(&f.app)
            .await
            .unwrap();
    }
    #[tokio::test]
    async fn fresh_policy_seeds_explicit_tiers_into_the_policy_file() {
        let f = Fixture::new().await;
        let repo = f.repo();
        repo.write_access_policy(&json!({"schema_version":1,"registration":"open","revision":1}))
            .unwrap();
        repo.init_policy_tiers().await.unwrap();
        let policy = repo.read_access_policy().unwrap();
        assert_eq!(policy["revision"], 2);
        for id in ["free", "administrator"] {
            let tier: crate::Tier = serde_json::from_value(policy["tiers"][id].clone()).unwrap();
            tier.validate().unwrap();
        }
        // An existing tier set is never replaced.
        repo.init_policy_tiers().await.unwrap();
        assert_eq!(repo.read_access_policy().unwrap(), policy);
    }
}
