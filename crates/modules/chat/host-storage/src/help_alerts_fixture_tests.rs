//! An installation with one agent, its staff and one chat where `ana` waits, over real database
//! files. Shared by path with the tests of `webagent-push`, which send and list these requests;
//! the module that includes it brings `recipients`, `stage` and `SharedChatStore`.
// Each of the two crates uses only part of it.
#![allow(dead_code)]
use super::{recipients, stage, SharedChatStore};
use serde_json::{json, Value};
use webagent_accounts_host::AccountsStore;
use webagent_chat::help::HelpRequest;
use webagent_host_core::now;
use webagent_storage_host::StorageStore;

pub const AGENT: &str = "helper";
pub const CHAT: &str = "chat-1";
pub const REASON: &str = "private reason";

pub struct Team {
    pub root: tempfile::TempDir,
    pub store: StorageStore,
}

/// Agent `helper` of `olga` with the Operator `oscar`, and people who are no staff: the member
/// `vera`, the removed Operator `rene`, the suspended one `susan`, the test account `tess` and the
/// installation administrator `admin`. `ana` owns the chat.
pub async fn team() -> Team {
    let root = tempfile::tempdir().unwrap();
    let core = webagent_host_core::test_support::store_core(root.path(), "admin").await;
    core.accounts_repository().initialize().await.unwrap();
    let team = Team {
        root,
        store: StorageStore { core },
    };
    let store = &team.store;
    store.shared_schema().await.unwrap();
    store.ensure_default_agent_directory().await.unwrap();
    for (user, tier, status) in [
        ("admin", "administrator", "active"),
        ("olga", "free", "active"),
        ("oscar", "free", "active"),
        ("vera", "free", "active"),
        ("rene", "free", "active"),
        ("susan", "free", "suspended"),
        ("tess", "free", "active"),
        ("ana", "free", "active"),
    ] {
        team.account(user, tier, status).await;
    }
    sqlx::query("INSERT INTO user_profiles(user_id,value) VALUES('ana',?)")
        .bind(store.seal_account(&json!({"display_name":"Ana"})).unwrap())
        .execute(&store.accounts_pool)
        .await
        .unwrap();
    team.agent("shared_default", "admin").await;
    team.agent(AGENT, "olga").await;
    for (user, relationship, operator) in [
        ("oscar", "member", true),
        ("vera", "member", false),
        ("rene", "revoked", false),
        ("susan", "member", true),
        ("tess", "member", true),
    ] {
        team.member(user, relationship, operator).await;
    }
    store
        .register_shared_session("ana", CHAT, AGENT)
        .await
        .unwrap();
    team.chat("operator_reviewable", "active").await;
    team
}

impl Team {
    pub async fn account(&self, user: &str, tier: &str, status: &str) {
        let test = user == "tess";
        let account = json!({"user_id":user,"username":user,"status":status,"tier_id":tier,
            "access_revision":1,"generation":"g1","is_approved":true,"is_test_account":test});
        sqlx::query(
            "INSERT OR REPLACE INTO user_accounts(user_id,username,value,is_test_account) \
             VALUES(?,?,?,?)",
        )
        .bind(user)
        .bind(user)
        .bind(self.store.seal_account(&account).unwrap())
        .bind(test)
        .execute(&self.store.accounts_pool)
        .await
        .unwrap();
    }

    pub async fn agent(&self, agent: &str, owner: &str) {
        sqlx::query("INSERT OR IGNORE INTO agent_directory(id,owner_id) VALUES(?,?)")
            .bind(agent)
            .bind(owner)
            .execute(&self.store.app_pool)
            .await
            .unwrap();
        let view = self.store.for_agent(agent).await.unwrap();
        sqlx::query(
            "INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,\
             created_at,updated_at) VALUES(?,'Helper','','','','active',?,1,0,0)",
        )
        .bind(agent)
        .bind(view.seal_agent(&json!({"owner_id":owner})).unwrap())
        .execute(&view.agent_pool)
        .await
        .unwrap();
    }

    /// `user`'s membership of the agent; `operator` with `member` makes them an Operator.
    pub async fn member(&self, user: &str, relationship: &str, operator: bool) {
        let view = self.store.for_agent(AGENT).await.unwrap();
        let member = json!({"user_id":user,"agent_id":AGENT,"relationship":relationship,
            "agent_administrator":operator,"revision":1});
        sqlx::query(
            "INSERT OR REPLACE INTO agent_memberships(user_id,agent_id,value) VALUES(?,?,?)",
        )
        .bind(user)
        .bind(AGENT)
        .bind(view.seal_agent(&member).unwrap())
        .execute(&view.agent_pool)
        .await
        .unwrap();
    }

    pub async fn chat(&self, privacy: &str, status: &str) {
        let session = json!({"id":CHAT,"agent_id":AGENT,"title":"private title","status":status,
            "conversation_privacy":privacy,"created_at":1,"last_active_at":1});
        self.owned("session", &session).await;
    }

    async fn owned(&self, kind: &str, document: &Value) {
        let ana = self.store.for_user("ana").await.unwrap();
        ana.put(&format!("{kind}:{CHAT}"), document).await.unwrap();
    }

    /// The chat's newest request as it stands.
    pub async fn help(&self, request: &str, status: &str, at: u64) -> HelpRequest {
        let help = json!({"id":request,"status":status,"requested_by":"ana","requested_at":at,
            "reason":REASON});
        self.owned("shared_help", &help).await;
        HelpRequest::read(&help).unwrap()
    }

    /// `ana` asks at `at`; the relay has moved the alerts.
    pub async fn ask(&self, request: &str, at: u64) {
        let help = self.help(request, "pending", at).await;
        let people = recipients(&self.store, AGENT, "ana", "ana").await.unwrap();
        let ana = self.store.for_user("ana").await.unwrap();
        let mut tx = ana.pool.begin().await.unwrap();
        stage(&ana, &mut tx, CHAT, AGENT, &help, &people)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        ana.relay_notifications().await.unwrap();
    }

    /// Turns on a device `d-{user}`.
    pub async fn device(&self, user: &str) {
        sqlx::query(
            "INSERT INTO push_device(id,user_id,service,address_digest,sealed,key_id,proof,\
             status,generation,auth_key,auth_expires,created_at,opened_at) \
             VALUES('d-'||?,?,'google',?,x'00','k','p','on','g1','auth:x',0,?,?)",
        )
        .bind(user)
        .bind(user)
        .bind(user)
        .bind(i64::try_from(now()).unwrap())
        .bind(i64::try_from(now()).unwrap())
        .execute(&self.store.app_pool)
        .await
        .unwrap();
    }

    /// `person request` of every alert.
    pub async fn alerts(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT user_id||' '||request_id FROM help_alerts ORDER BY user_id")
            .fetch_all(&self.store.app_pool)
            .await
            .unwrap()
    }
}
