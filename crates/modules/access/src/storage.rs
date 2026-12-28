//! Borrowed, already scoped resources. Storage retains keys, routing and live encryption policy.
use anyhow::{anyhow, Result};
use serde_json::Value;
use sqlx::SqlitePool;
use std::path::Path;
/// Existing Storage encoding operations only; Access SQL and decisions are never callbacks.
pub trait RecordCodec: Sync {
    fn seal(&self, value: &Value) -> Result<Vec<u8>>;
    fn unseal(&self, value: &[u8]) -> Result<Value>;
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
        self.0.seal(value)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        self.0.unseal(value)
    }
}
pub struct Repository<'a, C: RecordCodec> {
    pub(crate) root: &'a Path,
    pub(crate) app_pool: &'a SqlitePool,
    pub(crate) agent_pool: &'a SqlitePool,
    agent_id: &'a str,
    actor_id: &'a str,
    codec: &'a C,
    accounts_codec: AccountsCodec<'a, C>,
}
impl<'a, C: RecordCodec> Repository<'a, C> {
    /// Trusted root composition supplies existing pools with their bound agent identity.
    pub fn new(
        root: &'a Path,
        app_pool: &'a SqlitePool,
        agent_pool: &'a SqlitePool,
        agent_id: &'a str,
        actor_id: &'a str,
        codec: &'a C,
    ) -> Self {
        Self {
            root,
            app_pool,
            agent_pool,
            agent_id,
            actor_id,
            codec,
            accounts_codec: AccountsCodec(codec),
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
        webagent_accounts::Repository::new(self.app_pool, &self.accounts_codec)
    }
    /// [`Self::account_by_id`] of a record read by the caller (see `live_access`).
    pub(crate) fn account_state_of(&self, blob: &[u8]) -> Result<Value> {
        self.accounts().account_state_of(blob)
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
        Ok(ids)
    }
}

#[cfg(test)]
pub(crate) mod integration_tests {
    use super::*;
    use crate::{AccountStatus, Permission, Relationship};
    use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit, Nonce};
    use serde_json::json;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use std::sync::atomic::{AtomicU64, Ordering};

    pub(crate) struct Codec {
        cipher: Aes256Gcm,
        nonce: AtomicU64,
    }
    impl Codec {
        fn new() -> Self {
            Self {
                cipher: Aes256Gcm::new_from_slice(&[19; 32]).unwrap(),
                nonce: AtomicU64::new(1),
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
        fn encode_application(&self, v: &Value) -> Result<Vec<u8>> {
            self.seal(v)
        }
    }
    pub(crate) struct Fixture {
        pub(crate) root: tempfile::TempDir,
        pub(crate) app: SqlitePool,
        pub(crate) agent: SqlitePool,
        pub(crate) codec: Codec,
    }
    impl Fixture {
        /// Adds the signed-out visitors' tier; an account on it is a guest.
        fn add_guest_tier(&self) {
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
            let agent = pool(root.path().join("agent.db")).await;
            sqlx::raw_sql("CREATE TABLE user_accounts(user_id TEXT PRIMARY KEY,username TEXT,value BLOB,auth_epoch INTEGER NOT NULL DEFAULT 0);
                CREATE TABLE user_profiles(user_id TEXT PRIMARY KEY,value BLOB);
                CREATE TABLE agent_directory(id TEXT PRIMARY KEY,owner_id TEXT);
                CREATE TABLE agent_memberships(user_id TEXT,agent_id TEXT,value BLOB,PRIMARY KEY(user_id,agent_id));
                CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT,kind TEXT,payload BLOB);
                CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB);").execute(&app).await.unwrap();
            crate::billing_link::schema(&app).await.unwrap();
            webagent_usage::catalog_calls::schema(&app).await.unwrap();
            sqlx::raw_sql("CREATE TABLE agents(id TEXT PRIMARY KEY,status TEXT,metadata BLOB,revision INTEGER,updated_at INTEGER);
                CREATE TABLE agent_memberships(user_id TEXT,agent_id TEXT,value BLOB,PRIMARY KEY(user_id,agent_id));
                CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB);").execute(&agent).await.unwrap();
            let f = Self {
                root,
                app,
                agent,
                codec: Codec::new(),
            };
            let repo = f.repo();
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
                    .execute(&f.app)
                    .await
                    .unwrap();
                sqlx::query("INSERT INTO user_profiles VALUES(?,?)")
                    .bind(id)
                    .bind(f.codec.seal(&json!({"is_admin":id=="admin"})).unwrap())
                    .execute(&f.app)
                    .await
                    .unwrap();
            }
            sqlx::query("INSERT INTO agent_directory VALUES('shared_default','admin')")
                .execute(&f.app)
                .await
                .unwrap();
            sqlx::query("INSERT INTO agents VALUES('shared_default','active',?,1,0)")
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
            let agent = f.agent.clone();
            handles.push(std::thread::spawn(move || {
                let codec = Codec::new();
                let repo = Repository::new(&root, &app, &agent, "shared_default", "admin", &codec);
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
            .execute(&f.app)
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
        sqlx::raw_sql("CREATE TABLE agents(id TEXT PRIMARY KEY,status TEXT,metadata BLOB,revision INTEGER,updated_at INTEGER);
            CREATE TABLE agent_memberships(user_id TEXT,agent_id TEXT,value BLOB,PRIMARY KEY(user_id,agent_id));
            CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB);").execute(&agent_b).await.unwrap();
        sqlx::query("INSERT INTO agent_directory VALUES('agent_b','admin')")
            .execute(&f.app)
            .await
            .unwrap();
        sqlx::query("INSERT INTO agents VALUES('agent_b','active',?,1,0)")
            .bind(f.codec.seal(&json!({"owner_id":"admin"})).unwrap())
            .execute(&agent_b)
            .await
            .unwrap();
        f.add_guest_tier();
        // Both are guests: under Registered only a stored membership lets a guest in.
        let alice = json!({"user_id":"alice","username":"alice","status":"active","role":"guest","tier_id":"anonymous","access_revision":1,"generation":"initial","is_approved":true});
        sqlx::query("UPDATE user_accounts SET value=? WHERE user_id='alice'")
            .bind(f.codec.seal(&alice).unwrap())
            .execute(&f.app)
            .await
            .unwrap();
        let bob = json!({"user_id":"bob","username":"bob","status":"active","role":"guest","tier_id":"anonymous","access_revision":1,"generation":"initial","is_approved":true});
        sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES('bob','bob',?)")
            .bind(f.codec.seal(&bob).unwrap())
            .execute(&f.app)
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
        sqlx::raw_sql("CREATE TABLE agents(id TEXT PRIMARY KEY,status TEXT,metadata BLOB,revision INTEGER,updated_at INTEGER);
            CREATE TABLE agent_memberships(user_id TEXT,agent_id TEXT,value BLOB,PRIMARY KEY(user_id,agent_id));
            CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB);").execute(&agent_c).await.unwrap();
        sqlx::query("INSERT INTO agent_directory VALUES('agent_c','owner_c')")
            .execute(&f.app)
            .await
            .unwrap();
        sqlx::query("INSERT INTO agents VALUES('agent_c','active',?,1,0)")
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
            let app = f.app.clone();
            async move {
                sqlx::query(
                    "INSERT OR REPLACE INTO user_accounts(user_id,username,value) VALUES(?,?,?)",
                )
                .bind(id)
                .bind(id)
                .bind(value)
                .execute(&app)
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
        let bytes: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM user_accounts WHERE user_id='alice'")
                .fetch_one(&f.app)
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
                .execute(&f.app)
                .await
                .unwrap();
            sqlx::query("INSERT INTO user_profiles VALUES(?,?)")
                .bind(id)
                .bind(f.codec.seal(&json!({"is_admin":false})).unwrap())
                .execute(&f.app)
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
            .execute(&f.app)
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
                .fetch_one(&f.app)
                .await
                .unwrap();
        repo.migrate_access_v1().await.unwrap();
        let after: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM user_accounts WHERE user_id='admin'")
                .fetch_one(&f.app)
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
        sqlx::raw_sql("PRAGMA foreign_keys=ON; DROP TABLE agent_memberships;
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
