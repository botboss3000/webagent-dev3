use super::*;
use crate::{
    repository::{RecordCodec, Repository},
    service::{Access, AccountChats, Effects, Service, Storage},
};
use anyhow::{anyhow, bail};
use sqlx::{
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
    Row, SqlitePool,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex,
    },
};
use webagent_access::{AccountStatus, Principal, Relationship, Role};

struct Fixture {
    _root: tempfile::TempDir,
    pools: BTreeMap<String, SqlitePool>,
    receipts: Mutex<BTreeMap<String, Value>>,
    registered: Mutex<BTreeSet<String>>,
    allowed: AtomicBool,
    active: AtomicBool,
    guest: AtomicBool,
    fail_receipt: AtomicBool,
    pool_reads: AtomicUsize,
    stopped_runs: AtomicUsize,
    erase_hangs: AtomicBool,
    deleting: AtomicBool,
    events: Mutex<Vec<Value>>,
    gate: webagent_gate::Gate,
}
impl RecordCodec for Fixture {
    // Fixture encoding distinguishes tenant scope; production uses the existing Storage codec.
    fn seal(&self, v: &Value) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&json!({"scope":"creation","value":v}))?)
    }
    fn unseal(&self, v: &[u8]) -> Result<Value> {
        let record: Value = serde_json::from_slice(v)?;
        if record["scope"] != "creation" {
            bail!("Wrong codec scope");
        }
        Ok(record["value"].clone())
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
    fn seal_agent_for(&self, agent: &str, v: &Value) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&json!({"scope":agent,"value":v}))?)
    }
    fn unseal_agent_for(&self, agent: &str, v: &[u8]) -> Result<Value> {
        let record: Value = serde_json::from_slice(v)?;
        if record["scope"] != agent {
            bail!("Wrong tenant");
        }
        Ok(record["value"].clone())
    }
}
impl Storage for Fixture {
    async fn agent_ids(&self) -> Result<Vec<String>> {
        Ok(self.registered.lock().unwrap().iter().cloned().collect())
    }
    async fn agent_pool(&self, id: &str) -> Result<SqlitePool> {
        self.pool_reads.fetch_add(1, Ordering::SeqCst);
        self.pools
            .get(id)
            .cloned()
            .ok_or_else(|| anyhow!("Agent not found"))
    }
    async fn creation_pool(&self, id: &str) -> Result<SqlitePool> {
        self.agent_pool(id).await
    }
    async fn registered(&self, id: &str) -> Result<bool> {
        Ok(self.registered.lock().unwrap().contains(id))
    }
    async fn register(&self, id: &str, owner: &str) -> Result<()> {
        if !self.registered(id).await? {
            let pool = self.agent_pool(id).await?;
            let blob: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
                .bind(id)
                .fetch_one(&pool)
                .await?;
            let metadata = self.unseal(&blob)?;
            if metadata["owner_id"] != owner {
                bail!("Owner mismatch");
            }
            sqlx::query("UPDATE agents SET metadata=? WHERE id=?")
                .bind(self.seal_agent_for(id, &metadata)?)
                .bind(id)
                .execute(&pool)
                .await?;
            self.registered.lock().unwrap().insert(id.into());
        }
        Ok(())
    }
    async fn receipt(&self, key: &str) -> Result<Option<Value>> {
        Ok(self.receipts.lock().unwrap().get(key).cloned())
    }
    async fn save_receipt(&self, key: &str, value: &Value) -> Result<()> {
        if self.fail_receipt.load(Ordering::SeqCst) {
            bail!("Injected receipt failure");
        }
        self.receipts
            .lock()
            .unwrap()
            .insert(key.into(), value.clone());
        Ok(())
    }
}
impl Access for Fixture {
    async fn principal(&self) -> Result<Principal> {
        Ok(Principal {
            user_id: "owner".into(),
            status: if self.active.load(Ordering::SeqCst) {
                AccountStatus::Active
            } else {
                AccountStatus::Disabled
            },
            role: if self.guest.load(Ordering::SeqCst) {
                Role::Guest
            } else {
                Role::User
            },
            tier_id: "member".into(),
            access_revision: 1,
            test_account: false,
        })
    }
    async fn authority(&self, agent: &str, _write: bool) -> Result<Value> {
        if !self.allowed.load(Ordering::SeqCst) || agent == "foreign" {
            bail!("Denied");
        }
        Ok(json!({"can_manage":true,"owner_id":"owner"}))
    }
    async fn ensure_owner(
        &self,
        owner: &str,
        _agent: &str,
        relationship: Relationship,
    ) -> Result<()> {
        if owner != "owner" || relationship != Relationship::Owner {
            bail!("Owner mismatch");
        }
        Ok(())
    }
    async fn status_authority(&self, _agent: &str) -> Result<()> {
        Ok(())
    }
    async fn leave(&self, _agent: &str) -> Result<()> {
        Ok(())
    }
    async fn stop_own_runs(&self, _agent: &str) -> Result<()> {
        // Waits for ever when the caller holds the gate.
        drop(self.gate.lock().await);
        Ok(())
    }
}
impl Effects for Fixture {
    async fn seed_model(&self, _owner: &str, _agent: &str) -> Result<bool> {
        Ok(false)
    }
    async fn status_event(&self, value: &Value) -> Result<()> {
        self.events.lock().unwrap().push(value.clone());
        Ok(())
    }
    async fn stop_runs(&self, _agent: &str) -> Result<()> {
        // Waits for ever when the caller holds the gate.
        drop(self.gate.lock().await);
        self.stopped_runs.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    async fn stop_chats(&self, _agent: &str) -> Result<Vec<AccountChats>> {
        Ok(Vec::new())
    }
    async fn begin_deletion(&self, _agent: &str) -> Result<()> {
        self.deleting.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn deletion_begun(&self, _agent: &str) -> bool {
        self.deleting.load(Ordering::SeqCst)
    }
    async fn remove_files(&self, _agent: &str) {
        drop(self.gate.lock().await);
    }
    async fn erase_chats(&self, _agent: &str, _chats: &[AccountChats]) -> Result<()> {
        // Waits for ever when the caller holds the gate.
        drop(self.gate.lock().await);
        Ok(())
    }
    async fn erase(&self, _agent: &str) -> Result<()> {
        if self.erase_hangs.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        Ok(())
    }
    fn remove_folders(&self, _chats: Vec<AccountChats>) {}
}
fn request() -> NewAgent {
    NewAgent {
        client_request_id: "new-agent".into(),
        name: "  Research  ".into(),
        description: Some("Description".into()),
    }
}
impl Fixture {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let mut pools = BTreeMap::new();
        for id in [
            "shared_default".to_owned(),
            "foreign".to_owned(),
            request().id("owner").unwrap(),
        ] {
            let pool = SqlitePoolOptions::new()
                .max_connections(1)
                .connect_with(
                    SqliteConnectOptions::new()
                        .filename(root.path().join(format!("{id}.db")))
                        .create_if_missing(true),
                )
                .await
                .unwrap();
            sqlx::raw_sql("CREATE TABLE agents(id TEXT PRIMARY KEY,name TEXT NOT NULL,description TEXT NOT NULL,provider TEXT NOT NULL,model TEXT NOT NULL,status TEXT NOT NULL,metadata BLOB NOT NULL,revision INTEGER NOT NULL,created_at INTEGER NOT NULL,updated_at INTEGER NOT NULL,avatar_color TEXT NOT NULL DEFAULT '',avatar_image TEXT NOT NULL DEFAULT '',accounts_id TEXT NOT NULL DEFAULT 'app_accounts');
                CREATE TABLE retained_work(id TEXT PRIMARY KEY,agent_id TEXT NOT NULL);").execute(&pool).await.unwrap();
            pools.insert(id, pool);
        }
        let f = Self {
            _root: root,
            pools,
            receipts: Mutex::new(BTreeMap::new()),
            registered: Mutex::new(BTreeSet::from(["shared_default".into(), "foreign".into()])),
            allowed: AtomicBool::new(true),
            active: AtomicBool::new(true),
            guest: AtomicBool::new(false),
            fail_receipt: AtomicBool::new(false),
            pool_reads: AtomicUsize::new(0),
            stopped_runs: AtomicUsize::new(0),
            erase_hangs: AtomicBool::new(false),
            deleting: AtomicBool::new(false),
            events: Mutex::new(Vec::new()),
            gate: webagent_gate::Gate::new(),
        };
        for id in ["shared_default", "foreign"] {
            let metadata = json!({"owner_id":if id=="foreign"{"other"}else{"owner"},"ability_revision":8,"member_access":{"visitor_access":false},"tool_output_policy":{"keep":"neighbor"}});
            sqlx::query(
                "INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at,avatar_color) VALUES(?,?,'','openai_subscription','','active',?,1,1,1,?)",
            )
            .bind(id)
            .bind(id)
            .bind(f.seal_agent_for(id, &metadata).unwrap())
            .bind(crate::avatar::color_for(id))
            .execute(&f.pools[id])
            .await
            .unwrap();
        }
        f
    }
    fn service(&self) -> Service<'_, Self, Self, Self> {
        Service {
            storage: self,
            access: self,
            effects: self,
            gate: &self.gate,
        }
    }
    fn repo(&self) -> Repository<'_, Self> {
        Repository::new(&self.pools["shared_default"], "shared_default", self).unwrap()
    }
}

#[test]
fn metadata_validation_and_mode_selection() {
    let mut metadata = json!({"owner_id":"owner","ability_revision":7,"manager_incoming_message":{"enabled":true}});
    let update = IdentityUpdate {
        revision: 1,
        execution_modes: Some(json!([{"id":"review","label":" Review ","prompt":"Read only"}])),
        default_execution_mode: Some("review".into()),
        ..Default::default()
    };
    update.validate().unwrap();
    update.apply(&mut metadata).unwrap();
    assert_eq!(metadata["owner_id"], "owner");
    assert_eq!(metadata["ability_revision"], 7);
    assert_eq!(metadata["manager_incoming_message"]["enabled"], true);
    let config = modes::config(&metadata).unwrap();
    assert_eq!(
        modes::resolve(&config, "review").unwrap()["label"],
        "Review"
    );
    assert!(modes::resolve(&json!({}), "ask").is_err());
    assert!(modes::resolve(&config, "missing").is_err());
    assert!(IdentityUpdate {
        default_execution_mode: Some("missing".into()),
        ..Default::default()
    }
    .apply(&mut metadata)
    .is_err());
    let remove = IdentityUpdate {
        execution_modes: Some(json!([])),
        ..Default::default()
    };
    remove.apply(&mut metadata).unwrap();
    assert_eq!(metadata["default_execution_mode"], "ask");
    assert!(metadata.get("default_execution_mode_saved").is_none());
    assert_eq!(
        modes::config(&metadata).unwrap()["default_execution_mode_saved"],
        false
    );
}
#[test]
fn only_a_default_someone_saved_counts_as_the_agents_choice() {
    // Never chosen: the fallback "ask" is not a choice.
    let mut metadata = json!({});
    IdentityUpdate {
        execution_modes: Some(json!([])),
        ..Default::default()
    }
    .apply(&mut metadata)
    .unwrap();
    assert_eq!(
        modes::config(&metadata).unwrap()["default_execution_mode_saved"],
        false
    );
    // Saving Ask itself is a choice, and it stays one across later saves of other fields.
    IdentityUpdate {
        default_execution_mode: Some("ask".into()),
        ..Default::default()
    }
    .apply(&mut metadata)
    .unwrap();
    IdentityUpdate {
        execution_modes: Some(json!([])),
        ..Default::default()
    }
    .apply(&mut metadata)
    .unwrap();
    assert_eq!(
        modes::config(&metadata).unwrap()["default_execution_mode_saved"],
        true
    );
    // Saved before the mark existed: anything but the fallback was chosen.
    // An empty default takes the choice back, also of a stored non-Ask default.
    let mut chosen = json!({"default_execution_mode":"plan"});
    IdentityUpdate {
        default_execution_mode: Some(String::new()),
        ..Default::default()
    }
    .apply(&mut chosen)
    .unwrap();
    assert_eq!(chosen["default_execution_mode"], "ask");
    assert_eq!(
        modes::config(&chosen).unwrap()["default_execution_mode_saved"],
        false
    );
    let legacy = json!({"default_execution_mode":"plan"});
    assert_eq!(
        modes::config(&legacy).unwrap()["default_execution_mode_saved"],
        true
    );
}
#[test]
fn invalid_fields_and_mode_boundaries() {
    for raw in [
        json!({}),
        json!([{"id":"ask"},{"id":"ask"}]),
        json!([{"id":"Bad"}]),
        json!([{"id":"x","label":" "}]),
    ] {
        assert!(modes::normalize(&raw).is_err());
    }
    let custom: Vec<Value> = (0..17)
        .map(|i| json!({"id":format!("custom{i}")}))
        .collect();
    assert_eq!(
        modes::normalize(&json!(custom))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        20
    );
    let too_many: Vec<Value> = (0..18)
        .map(|i| json!({"id":format!("custom{i}")}))
        .collect();
    assert!(modes::normalize(&json!(too_many)).is_err());
    for name in [" ".to_owned(), "é".repeat(101)] {
        assert!(validate_identity(Some(&name), None).is_err());
    }
    assert!(validate_identity(None, Some(&"x".repeat(2001))).is_err());
    assert!(IdentityUpdate::default().validate().is_err());
    assert!(IdentityUpdate {
        revision: i64::MAX,
        name: Some("Valid".into()),
        ..Default::default()
    }
    .validate()
    .is_err());
    assert!(
        serde_json::from_value::<IdentityUpdate>(json!({"revision":1,"owner_id":"other"})).is_err()
    );
    assert!(serde_json::from_value::<NewAgent>(
        json!({"name":"Name","client_request_id":"id","model":"private"})
    )
    .is_err());
    assert!(validate_status(1, "archived").is_err());
    assert!(validate_status(i64::MAX as u64, "active").is_err());
}
#[tokio::test]
async fn revision_conflicts_preserve_neighbor_settings_and_other_tenants() {
    let f = Fixture::new().await;
    let service = f.service();
    let update = IdentityUpdate {
        revision: 1,
        name: Some(" Renamed ".into()),
        ..Default::default()
    };
    let saved = service.update("shared_default", &update, 5).await.unwrap();
    assert_eq!(saved["name"], "Renamed");
    assert_eq!(saved["revision"], 2);
    assert!(service.update("shared_default", &update, 6).await.is_err());
    let blob: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id='shared_default'")
        .fetch_one(&f.pools["shared_default"])
        .await
        .unwrap();
    let metadata = f.unseal_agent_for("shared_default", &blob).unwrap();
    assert_eq!(metadata["owner_id"], "owner");
    assert_eq!(metadata["ability_revision"], 8);
    assert_eq!(metadata["tool_output_policy"]["keep"], "neighbor");
    let row = sqlx::query("SELECT name,revision FROM agents")
        .fetch_one(&f.pools["foreign"])
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>("name"), "foreign");
    assert_eq!(row.get::<i64, _>("revision"), 1);
    assert!(f.unseal_agent_for("foreign", &blob).is_err());
}
#[tokio::test]
async fn unauthorized_and_inactive_callers_do_not_open_tenant_storage() {
    let f = Fixture::new().await;
    assert!(f.service().identity("foreign").await.is_err());
    assert_eq!(f.pool_reads.load(Ordering::SeqCst), 0);
    f.allowed.store(false, Ordering::SeqCst);
    assert!(f
        .service()
        .update(
            "shared_default",
            &IdentityUpdate {
                revision: 1,
                name: Some("Wrong".into()),
                ..Default::default()
            },
            2
        )
        .await
        .is_err());
    assert_eq!(f.pool_reads.load(Ordering::SeqCst), 0);
    f.active.store(false, Ordering::SeqCst);
    assert!(f.service().create(&request(), 2).await.is_err());
    assert!(f.service().list().await.is_err());
    assert_eq!(f.pool_reads.load(Ordering::SeqCst), 0);
}
#[tokio::test]
async fn creation_retries_reconcile_registered_row_after_receipt_failure() {
    let f = Fixture::new().await;
    f.fail_receipt.store(true, Ordering::SeqCst);
    assert!(f.service().create(&request(), 2).await.is_err());
    f.fail_receipt.store(false, Ordering::SeqCst);
    let saved = f.service().create(&request(), 3).await.unwrap();
    assert_eq!(saved["assignment_required"], true);
    assert_eq!(f.service().create(&request(), 4).await.unwrap(), saved);
    let mut changed = request();
    changed.name = "Other".into();
    assert!(f.service().create(&changed, 5).await.is_err());
    let id = request().id("owner").unwrap();
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM agents")
        .fetch_one(&f.pools[&id])
        .await
        .unwrap();
    assert_eq!(count, 1);
    let mut metadata: Value = f
        .unseal_agent_for(
            &id,
            &sqlx::query_scalar::<_, Vec<u8>>("SELECT metadata FROM agents")
                .fetch_one(&f.pools[&id])
                .await
                .unwrap(),
        )
        .unwrap();
    assert_eq!(metadata["ability_modes"]["codebase_admin"], "off");
    assert_eq!(metadata["owner_id"], "owner");
    metadata["creation_digest"] = json!("mismatch");
    sqlx::query("UPDATE agents SET metadata=?")
        .bind(f.seal_agent_for(&id, &metadata).unwrap())
        .execute(&f.pools[&id])
        .await
        .unwrap();
    f.receipts.lock().unwrap().clear();
    assert!(f.service().create(&request(), 6).await.is_err());
}
#[tokio::test]
async fn pre_registration_retry_and_guest_creation_rejection() {
    let f = Fixture::new().await;
    let req = request();
    let id = req.id("owner").unwrap();
    repository::create_record(&f.pools[&id], &f, &id, "owner", &req, false, 2)
        .await
        .unwrap();
    repository::create_record(&f.pools[&id], &f, &id, "owner", &req, false, 3)
        .await
        .unwrap();
    assert!(
        repository::create_record(&f.pools[&id], &f, &id, "other", &req, false, 3)
            .await
            .is_err()
    );
    assert!(
        repository::create_record(&f.pools[&id], &f, &id, "owner", &req, true, 3)
            .await
            .is_err()
    );
    f.guest.store(true, Ordering::SeqCst);
    assert!(f.service().create(&req, 4).await.is_err());
    f.guest.store(false, Ordering::SeqCst);
    assert_eq!(f.service().create(&req, 5).await.unwrap()["id"], id);
}
#[tokio::test]
async fn status_change_retains_references_and_stops_active_work() {
    let f = Fixture::new().await;
    sqlx::query("INSERT INTO retained_work VALUES('run-1','shared_default')")
        .execute(&f.pools["shared_default"])
        .await
        .unwrap();
    let saved = f
        .service()
        .set_status("shared_default", 1, "disabled")
        .await
        .unwrap();
    assert_eq!(saved["revision"], 2);
    assert_eq!(f.stopped_runs.load(Ordering::SeqCst), 1);
    assert_eq!(f.events.lock().unwrap().len(), 1);
    assert!(f
        .service()
        .set_status("shared_default", 1, "active")
        .await
        .is_err());
    assert_eq!(f.stopped_runs.load(Ordering::SeqCst), 1);
    assert_eq!(f.repo().status().await.unwrap()["status"], "disabled");
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM retained_work")
        .fetch_one(&f.pools["shared_default"])
        .await
        .unwrap();
    assert_eq!(count, 1);
    f.service()
        .set_status("shared_default", 2, "active")
        .await
        .unwrap();
    assert_eq!(f.repo().status().await.unwrap()["revision"], 3);
}
#[tokio::test]
async fn listing_filters_foreign_agents_and_projects_no_private_metadata() {
    let f = Fixture::new().await;
    let listed = f.service().list().await.unwrap();
    assert_eq!(listed["agents"].as_array().unwrap().len(), 1);
    assert_eq!(listed["agents"][0]["id"], "shared_default");
    assert!(listed["agents"][0].get("owner_id").is_none());
    assert!(listed["agents"][0].get("execution_modes").is_none());
    assert!(listed["agents"][0]["avatar_color"]
        .as_str()
        .is_some_and(|color| color.starts_with('#') && color.len() == 7));
}
#[tokio::test]
async fn metadata_reload_is_immediate_and_outer_transaction_rollback_is_preserved() {
    let f = Fixture::new().await;
    let update = IdentityUpdate {
        revision: 1,
        default_execution_mode: Some("plan".into()),
        ..Default::default()
    };
    let mut tx = f.pools["shared_default"].begin().await.unwrap();
    f.repo().update_in(&mut tx, &update, 2).await.unwrap();
    tx.rollback().await.unwrap();
    assert_eq!(
        f.repo().identity().await.unwrap()["default_execution_mode"],
        "ask"
    );
    f.repo().update(&update, 3).await.unwrap();
    assert_eq!(
        f.repo().identity().await.unwrap()["default_execution_mode"],
        "plan"
    );
    let mut tx = f.pools["shared_default"].begin().await.unwrap();
    let next = IdentityUpdate {
        revision: 2,
        default_execution_mode: Some("auto".into()),
        ..Default::default()
    };
    f.repo().update_in(&mut tx, &next, 4).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        f.repo().identity().await.unwrap()["default_execution_mode"],
        "auto"
    );
}

#[test]
fn stable_identity_matches_existing_request_digest_contract() {
    assert_eq!(
        request().id("owner").unwrap(),
        "agent-b96beffb9894ac16f293ad30dfcd08f8"
    );
    assert_ne!(
        request().id("owner").unwrap(),
        request().id("other").unwrap()
    );
    assert_eq!(
        request().receipt_key("owner"),
        "receipt:model-agent:owner:new-agent"
    );
}
async fn archive_status(f: &Fixture, id: &str) -> Value {
    Repository::new(&f.pools[id], id, f)
        .unwrap()
        .status()
        .await
        .unwrap()
}
/// #599: the chats are erased without the gate, and an erase that hangs gives the gate back and
/// leaves the archived agent for another try.
#[tokio::test]
async fn deleting_an_agent_holds_the_gate_only_briefly() {
    let wait = std::time::Duration::from_secs(20);
    let f = Fixture::new().await;
    let id = f.service().create(&request(), 2).await.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let revision = archive_status(&f, &id).await["revision"].as_u64().unwrap();
    f.service().set_archived(&id, revision, true).await.unwrap();
    f.erase_hangs.store(true, Ordering::SeqCst);
    let service = f.service();
    let error = tokio::time::timeout(wait, service.delete(&id, revision + 1))
        .await
        .expect("the deletion gives up")
        .unwrap_err();
    assert!(error.to_string().contains("try again"), "{error}");
    drop(
        tokio::time::timeout(wait, f.gate.lock())
            .await
            .expect("the gate is free again"),
    );
    // Its chats are gone, so it cannot come back to life; only the deletion goes on.
    let refused = service
        .set_archived(&id, revision + 1, false)
        .await
        .unwrap_err();
    assert_eq!(refused.to_string(), crate::service::DELETION_BEGUN);
    f.erase_hangs.store(false, Ordering::SeqCst);
    let deleted = tokio::time::timeout(wait, service.delete(&id, revision + 1))
        .await
        .expect("the retry ends")
        .unwrap();
    assert_eq!(deleted["deleted"], true);
}
#[tokio::test]
async fn archive_hides_stops_runs_unarchives_and_never_lifts_a_disable() {
    let f = Fixture::new().await;
    let id = f.service().create(&request(), 2).await.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let revision = archive_status(&f, &id).await["revision"].as_u64().unwrap();
    assert!(f
        .service()
        .set_archived("shared_default", 1, true)
        .await
        .is_err());
    assert!(f
        .service()
        .set_archived(&id, revision + 1, true)
        .await
        .is_err());
    let archived = f.service().set_archived(&id, revision, true).await.unwrap();
    assert_eq!(archived["status"], "archived");
    assert_eq!(f.stopped_runs.load(Ordering::SeqCst), 1);
    let listed = f.service().list().await.unwrap();
    assert!(listed["agents"]
        .as_array()
        .unwrap()
        .iter()
        .all(|a| a["id"] != id.as_str()));
    let error = f
        .service()
        .set_archived(&id, revision + 1, true)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "Agent is already archived");
    let unarchived = f
        .service()
        .set_archived(&id, revision + 1, false)
        .await
        .unwrap();
    assert_eq!(unarchived["status"], "active");
    assert_eq!(
        f.stopped_runs.load(Ordering::SeqCst),
        1,
        "unarchiving has no work to stop"
    );
    assert_eq!(f.events.lock().unwrap().len(), 2);
    f.service()
        .set_status(&id, revision + 2, "disabled")
        .await
        .unwrap();
    assert!(
        f.service()
            .set_archived(&id, revision + 3, false)
            .await
            .is_err(),
        "a disabled agent is not archived"
    );
    let archived = f
        .service()
        .set_archived(&id, revision + 3, true)
        .await
        .unwrap();
    assert_eq!(archived["status"], "archived_disabled");
    let listed = f.service().list().await.unwrap();
    assert!(listed["agents"]
        .as_array()
        .unwrap()
        .iter()
        .all(|a| a["id"] != id.as_str()));
    let unarchived = f
        .service()
        .set_archived(&id, revision + 4, false)
        .await
        .unwrap();
    assert_eq!(
        unarchived["status"], "disabled",
        "unarchiving keeps the disable"
    );
    assert_eq!(archive_status(&f, &id).await["status"], "disabled");
}

#[test]
fn admin_contact_email_accepts_plain_addresses_and_blank_clears() {
    assert_eq!(
        admin_contact_email(" admin@example.com ")
            .unwrap()
            .as_deref(),
        Some("admin@example.com")
    );
    assert_eq!(admin_contact_email("  ").unwrap(), None);
    for bad in [
        "admin",
        "@example.com",
        "admin@example",
        "admin@@example.com",
        "admin@example..com",
        "Admin <admin@example.com>",
        "admin@exa mple.com",
    ] {
        assert!(admin_contact_email(bad).is_err(), "{bad}");
    }
}

#[tokio::test]
async fn an_agent_changes_its_accounts_once_per_revision() {
    let f = Fixture::new().await;
    let repo = f.repo();
    let before = repo.accounts().await.unwrap();
    assert_eq!(
        (before.accounts_id.as_str(), before.revision),
        ("app_accounts", 1)
    );
    assert!(repo.set_accounts(&before, "app_accounts").await.is_err());
    let after = repo.set_accounts(&before, "acc_a").await.unwrap();
    assert_eq!(after, repo.accounts().await.unwrap());
    assert_eq!((after.accounts_id.as_str(), after.revision), ("acc_a", 2));
    // What was read before the change decides nothing any more.
    for to in ["acc_a", "acc_b"] {
        let refused = repo.set_accounts(&before, to).await.unwrap_err();
        assert_eq!(refused.to_string(), "Agent revision changed");
    }
    let other: String = sqlx::query_scalar("SELECT accounts_id FROM agents")
        .fetch_one(&f.pools["foreign"])
        .await
        .unwrap();
    assert_eq!(other, "app_accounts");
}
