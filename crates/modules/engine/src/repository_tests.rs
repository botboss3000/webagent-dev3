//! Production Engine SQL with encrypted SQLite and deliberately narrow same-transaction effect fixtures.
//! Owner fixtures prove transaction routing; existing root tests remain authority/codec/history integration evidence.
use crate::{ports::*, repository::Repository};
use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit, Nonce};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
    Sqlite, SqliteConnection, SqlitePool, Transaction,
};
use std::{
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use webagent_access::storage::RecordCodec;
struct Fixture {
    root: tempfile::TempDir,
    pool: SqlitePool,
    app: SqlitePool,
    cipher: Aes256Gcm,
    nonce: AtomicU64,
    gate: tokio::sync::RwLock<()>,
    invalidations: AtomicU64,
    reconciliations: AtomicU64,
}
impl Fixture {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        async fn open_pool(path: impl AsRef<Path>) -> SqlitePool {
            SqlitePoolOptions::new()
                .max_connections(4)
                .connect_with(
                    SqliteConnectOptions::new()
                        .filename(path)
                        .create_if_missing(true)
                        .journal_mode(SqliteJournalMode::Wal)
                        .busy_timeout(Duration::from_secs(2)),
                )
                .await
                .unwrap()
        }
        let pool = open_pool(root.path().join("user.db")).await;
        let app = open_pool(root.path().join("app.db")).await;
        sqlx::raw_sql("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB NOT NULL);
   CREATE TABLE run_index(id TEXT PRIMARY KEY,session_id TEXT,status TEXT,updated_at INTEGER,enqueue_seq INTEGER,lease_epoch INTEGER NOT NULL DEFAULT 0,lease_owner TEXT,lease_expires_at INTEGER NOT NULL DEFAULT 0);
   CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT,kind TEXT,payload BLOB,run_id TEXT);
   CREATE TABLE interactions(session_id TEXT,run_id TEXT,step TEXT,value BLOB,PRIMARY KEY(session_id,run_id,step));
   CREATE TABLE loop_events(seq INTEGER PRIMARY KEY AUTOINCREMENT,run_id TEXT,schema_version INTEGER,kind TEXT,payload BLOB,created_at INTEGER);
   CREATE TABLE publication_outbox(run_id TEXT PRIMARY KEY,schema_version INTEGER,payload BLOB,created_at INTEGER);
   CREATE TABLE notifications(event_key TEXT PRIMARY KEY,payload BLOB);
   CREATE TABLE fixture_effects(key TEXT PRIMARY KEY,value BLOB);
   CREATE TABLE chat(seq INTEGER PRIMARY KEY AUTOINCREMENT,id TEXT NOT NULL UNIQUE,session_id TEXT NOT NULL,run_id TEXT NOT NULL,role TEXT NOT NULL CHECK(role IN ('user','assistant','notice')),content BLOB NOT NULL,created_at INTEGER NOT NULL,terminal_run_id TEXT UNIQUE);").execute(&pool).await.unwrap();
        // The revision tables and triggers every account database gets when its pool opens.
        webagent_storage::revisions::install_user(&pool)
            .await
            .unwrap();
        Self {
            root,
            pool,
            app,
            cipher: Aes256Gcm::new_from_slice(&[19; 32]).unwrap(),
            nonce: AtomicU64::new(1),
            gate: Default::default(),
            invalidations: AtomicU64::new(0),
            reconciliations: AtomicU64::new(0),
        }
    }
    fn repo(&self) -> Repository<'_, Self, Self, Self, Self, Self> {
        Repository::new(
            self.root.path(),
            &self.pool,
            &self.app,
            "shared_default",
            self,
            self,
            self,
            self,
            self,
        )
    }
    async fn document(&self, key: &str, value: &Value) {
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
            .bind(key)
            .bind(self.seal(value).unwrap())
            .execute(&self.pool)
            .await
            .unwrap();
    }
    async fn initial(&self) -> Value {
        self.document(
            "session:s",
            &json!({"id":"s","agent_id":"shared_default","status":"active"}),
        )
        .await;
        let mut run = json!({"id":"r","session_id":"s","agent_id":"shared_default","requester_user_id":"admin","status":"queued","generation":"seed","lease_epoch":0,"run_revision":0,"input":[],"updated_at":1,"turns":0});
        self.repo()
            .save_run(&mut run, "run_status", &json!({}))
            .await
            .unwrap();
        run
    }
    async fn docs(&self) -> Vec<(String, Vec<u8>)> {
        sqlx::query_as("SELECT key,value FROM docs ORDER BY key")
            .fetch_all(&self.pool)
            .await
            .unwrap()
    }
    async fn count(&self, table: &str) -> i64 {
        sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
    async fn effect(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        key: &str,
        value: &Value,
    ) -> Result<()> {
        sqlx::query("INSERT INTO fixture_effects(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value").bind(key).bind(self.seal(value)?).execute(&mut **tx).await?;
        Ok(())
    }
}
impl RecordCodec for Fixture {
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
                .map_err(|_| anyhow!("Encryption failed"))?,
        );
        Ok(bytes)
    }
    fn unseal(&self, bytes: &[u8]) -> Result<Value> {
        if bytes.len() < 28 {
            return Err(anyhow!("Invalid encrypted record"));
        }
        let raw = self
            .cipher
            .decrypt(Nonce::from_slice(&bytes[..12]), &bytes[12..])
            .map_err(|_| anyhow!("Storage authentication failed"))?;
        Ok(serde_json::from_slice(&raw)?)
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
impl Records for Fixture {
    fn current_user_id(&self) -> &str {
        "admin"
    }
    fn encode_user_record(&self, v: &Value) -> Result<Vec<u8>> {
        self.seal(v)
    }
    fn context_gate(&self) -> &tokio::sync::RwLock<()> {
        &self.gate
    }
    fn invalidate(&self, _: &[String]) {
        self.invalidations.fetch_add(1, Ordering::SeqCst);
    }
    fn invalidate_context(&self, _: &str) {
        self.invalidations.fetch_add(1, Ordering::SeqCst);
    }
    fn reasoning_hashes(&self, _: &[Value]) -> Result<Vec<String>> {
        Ok(vec![])
    }
    async fn decode_document<'a>(
        &'a self,
        _: &'a mut SqliteConnection,
        raw: &'a [u8],
    ) -> Result<Value> {
        self.unseal(raw)
    }
    async fn write_document<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        key: &'a str,
        v: &'a Value,
    ) -> Result<()>
    where
        'c: 'a,
    {
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value").bind(key).bind(self.seal(v)?).execute(&mut **tx).await?;
        Ok(())
    }
}
impl ChatEffects for Fixture {
    async fn require_active_session<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        sid: &'a str,
    ) -> Result<()>
    where
        'c: 'a,
    {
        let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(format!("session:{sid}"))
            .fetch_one(&mut **tx)
            .await?;
        if self.unseal(&raw)?["status"] != "active" {
            return Err(anyhow!("Fixture session inactive"));
        }
        Ok(())
    }
    async fn require_chat<'a, 'c>(
        &'a self,
        _: &'a mut Transaction<'c, Sqlite>,
        _: &'a Value,
    ) -> Result<()>
    where
        'c: 'a,
    {
        Ok(())
    }
    async fn insert_interaction<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        sid: &'a str,
        rid: &'a str,
        step: &'a str,
        v: &'a Value,
    ) -> Result<()>
    where
        'c: 'a,
    {
        sqlx::query("INSERT INTO interactions(session_id,run_id,step,value) VALUES(?,?,?,?)")
            .bind(sid)
            .bind(rid)
            .bind(step)
            .bind(self.seal(v)?)
            .execute(&mut **tx)
            .await?;
        Ok(())
    }
    async fn attach_execution_metadata<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        _: &'a str,
        _: &'a str,
        _: &'a str,
        v: &'a Value,
    ) -> Result<()>
    where
        'c: 'a,
    {
        self.effect(tx, "execution_metadata", v).await
    }
    async fn insert_working_message<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        _: &'a str,
        _: &'a str,
        _: &'a str,
        text: &'a str,
    ) -> Result<()>
    where
        'c: 'a,
    {
        self.effect(tx, "working", &json!(text)).await
    }
    async fn replace_live_message<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        _: &'a str,
        _: &'a str,
        _: &'a str,
        text: &'a str,
    ) -> Result<()>
    where
        'c: 'a,
    {
        self.effect(tx, "live", &json!(text)).await
    }
    async fn drop_live_message<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        _: &'a str,
        _: &'a str,
    ) -> Result<()>
    where
        'c: 'a,
    {
        self.effect(tx, "drop_live", &Value::Null).await
    }
    async fn keep_live_message<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        _: &'a str,
        _: &'a str,
    ) -> Result<()>
    where
        'c: 'a,
    {
        self.effect(tx, "keep_live", &Value::Null).await
    }
    async fn insert_chat<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        _: &'a str,
        _: &'a str,
        _: &'a str,
        v: &'a Value,
    ) -> Result<()>
    where
        'c: 'a,
    {
        self.effect(tx, "final_chat", v).await
    }
    async fn queue_session_naming<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        _: &'a str,
        v: &'a Value,
    ) -> Result<()>
    where
        'c: 'a,
    {
        self.effect(tx, "naming", v).await
    }
    async fn followup_publication_guard<'a, 'c>(
        &'a self,
        _: &'a mut Transaction<'c, Sqlite>,
        _: &'a str,
    ) -> Result<()>
    where
        'c: 'a,
    {
        Ok(())
    }
}

impl AdmissionEffects for Fixture {
    async fn requester_claim_ready<'a>(
        &'a self,
        _: &'a Value,
        _: &'a str,
        _: Capacity,
    ) -> Result<bool> {
        Ok(true)
    }
    async fn release_run_place<'a>(&'a self, _: &'a str) -> Result<()> {
        Ok(())
    }
    async fn release_places_of_gone_loops<'a>(&'a self, _: &'a [String]) -> Result<()> {
        Ok(())
    }
    async fn reconcile_requester_slots<'a>(&'a self) -> Result<()> {
        self.reconciliations.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    async fn reserve_requester_run<'a>(&'a self, _: &'a Value) -> Result<()> {
        Ok(())
    }
    async fn retake_requester_slot<'a>(&'a self, _: &'a Value) -> Result<()> {
        Ok(())
    }
}
impl NotificationEffects for Fixture {
    async fn stage_run_notification<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        v: &'a Value,
    ) -> Result<()>
    where
        'c: 'a,
    {
        let key = format!(
            "checkpoint:{}:{}",
            v["id"].as_str().unwrap(),
            v["run_revision"]
        );
        self.stage_notification(tx, &key, "checkpoint", "s", Some("r"), None)
            .await
    }
    async fn stage_notification<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        key: &'a str,
        kind: &'a str,
        sid: &'a str,
        rid: Option<&'a str>,
        status: Option<&'a str>,
    ) -> Result<()>
    where
        'c: 'a,
    {
        sqlx::query("INSERT INTO notifications(event_key,payload) VALUES(?,?)")
            .bind(key)
            .bind(self.seal(&json!({"kind":kind,"sid":sid,"rid":rid,"status":status}))?)
            .execute(&mut **tx)
            .await?;
        Ok(())
    }
}
impl UsageEffects for Fixture {
    async fn stage_run_usage_in<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        v: &'a Value,
    ) -> Result<Value>
    where
        'c: 'a,
    {
        let value = json!({"input_tokens":v["turns"].as_u64().unwrap_or(0)});
        self.write_document(tx, "session_usage:s", &value).await?;
        Ok(value)
    }
}

#[tokio::test]
async fn competing_claim_and_checkpoint_commit_only_one_fenced_transition() {
    let f = Fixture::new().await;
    let seed = f.initial().await;
    let mut one = seed.clone();
    let mut two = seed.clone();
    let r = f.repo();
    let (a, b) = tokio::join!(
        r.claim_run(&mut one, "worker-a", "generation-a"),
        r.claim_run(&mut two, "worker-b", "generation-b")
    );
    assert_eq!(
        usize::from(matches!(a, Ok(true))) + usize::from(matches!(b, Ok(true))),
        1
    );
    let winner = if matches!(a, Ok(true)) {
        assert_eq!(two, seed);
        one
    } else {
        assert_eq!(one, seed);
        two
    };
    let saved = f.repo().read_run("r").await.unwrap().unwrap();
    assert_eq!(saved, winner);
    assert_eq!(saved["lease_epoch"], 1);
    assert_eq!(saved["run_revision"], 2);
    assert_eq!(f.count("loop_events").await, 2);
    assert_eq!(f.count("notifications").await, 2);
    let mut left = winner.clone();
    let mut right = winner.clone();
    left["turns"] = json!(1);
    right["turns"] = json!(2);
    let r = f.repo();
    let payload = json!({});
    let (a, b) = tokio::join!(
        r.save_run(&mut left, "run_status", &payload),
        r.save_run(&mut right, "run_status", &payload)
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    let saved = f.repo().read_run("r").await.unwrap().unwrap();
    assert_eq!(saved["run_revision"], 3);
    assert!(saved["turns"] == 1 || saved["turns"] == 2);
    assert_eq!(f.count("loop_events").await, 3);
    assert_eq!(f.count("notifications").await, 3);
    let index: (i64, String, i64) = sqlx::query_as(
        "SELECT lease_epoch,lease_owner,lease_expires_at FROM run_index WHERE id='r'",
    )
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(index.0, 1);
    assert_eq!(Some(index.1.as_str()), saved["lease_owner"].as_str());
    assert!(index.2 > 0);
}

#[tokio::test]
async fn late_loop_event_abort_rolls_back_staged_ledger_history_notification_and_publication() {
    let f = Fixture::new().await;
    let mut run = f.initial().await;
    let task = json!({"id":"delivery","user_id":"admin","session_id":"s","status":"completed","revision":0,"result":"synthetic retained evidence"});
    assert!(f.repo().background_cas(&task, None).await.unwrap());
    let before = f.docs().await;
    let invalidations = f.invalidations.load(Ordering::SeqCst);
    let before_events = f.count("loop_events").await;
    let before_notifications = f.count("notifications").await;
    let before_effects = f.count("fixture_effects").await;
    run["background_delivered"] = json!(["delivery"]);
    run["status"] = json!("completed");
    run["turns"] = json!(1);
    run["input"] = json!([{"type":"function_call_output","call_id":"call","output":"synthetic tool evidence"}]);
    run["_tool_execution_metadata"] = json!({"call":{"source":"fixture"}});
    run["_context_assets_write"] = json!({"scope":crate::context_ledger::scope_key("shared_default","admin"),"expected_revision":0,"state":{"revision":1}});
    let staged = run.clone();
    let output =
        json!({"output":[{"type":"message","content":[{"text":"Done"}]}],"terminal_text":"Done"});
    sqlx::raw_sql("CREATE TRIGGER reject_late_loop_event BEFORE INSERT ON loop_events WHEN NEW.kind='model_output' BEGIN SELECT RAISE(ABORT,'fixture late loop event'); END;").execute(&f.pool).await.unwrap();
    let error = f
        .repo()
        .save_run(&mut run, "model_output", &output)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("fixture late loop event"));
    assert_eq!(f.count("background_task_delivery").await, 0);
    let task = f.repo().background_get("delivery").await.unwrap().unwrap();
    assert!(task["delivery_run_id"].is_null());
    assert_eq!(task["revision"], 0);
    assert_eq!(run, staged);
    assert_eq!(f.docs().await, before);
    assert_eq!(f.count("interactions").await, 0);
    assert_eq!(f.count("publication_outbox").await, 0);
    assert_eq!(f.count("loop_events").await, before_events);
    assert_eq!(f.count("notifications").await, before_notifications);
    assert_eq!(f.count("fixture_effects").await, before_effects);
    assert_eq!(f.invalidations.load(Ordering::SeqCst), invalidations);
    assert_eq!(f.reconciliations.load(Ordering::SeqCst), 0);
    sqlx::raw_sql("DROP TRIGGER reject_late_loop_event")
        .execute(&f.pool)
        .await
        .unwrap();
    f.repo()
        .save_run(&mut run, "model_output", &output)
        .await
        .unwrap();
    assert_eq!(run["run_revision"], 2);
    assert!(run.get("_context_assets_write").is_none());
    assert_eq!(run["context_assets_revision"], 1);
    assert_eq!(f.count("interactions").await, 2);
    assert_eq!(f.count("publication_outbox").await, 1);
    assert_eq!(f.count("loop_events").await, before_events + 1);
    assert_eq!(f.count("notifications").await, before_notifications + 1);
    assert_eq!(f.count("background_task_delivery").await, 1);
    let task = f.repo().background_get("delivery").await.unwrap().unwrap();
    assert_eq!(task["delivery_run_id"], "r");
    assert_eq!(task["revision"], 1);
    assert!(f
        .repo()
        .background_scan(Some("s"))
        .await
        .unwrap()
        .is_empty());
    let mut other = run.clone();
    other["id"] = json!("foreign-delivery");
    let mut tx = f.pool.begin().await.unwrap();
    assert!(f
        .repo()
        .background_claim_delivery(&mut tx, &other)
        .await
        .is_err());
    tx.rollback().await.unwrap();
    // The finished run's input copy is dropped from both the stored and the caller's copy.
    let saved = f.repo().read_run("r").await.unwrap().unwrap();
    assert_eq!(saved, run);
    assert_eq!(run["input"], json!([]));
    let rows = f.docs().await;
    let outbox = f.count("publication_outbox").await;
    f.repo()
        .save_run(&mut run, "model_output", &output)
        .await
        .unwrap();
    assert_eq!(f.docs().await, rows);
    assert_eq!(f.count("publication_outbox").await, outbox);
    assert_eq!(f.reconciliations.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn model_steps_after_a_resume_keep_their_own_history_keys() {
    let f = Fixture::new().await;
    let mut run = f.initial().await;
    for call in ["before-resume", "after-resume"] {
        crate::runtime::run::advance_turn(&mut run);
        let output = json!({"output":[{"type":"function_call","call_id":call,"name":"file_read","arguments":"{}"}]});
        f.repo()
            .save_run(&mut run, "model_output", &output)
            .await
            .unwrap();
        // An explicit resume restarts the turn budget.
        run["turns"] = json!(0);
    }
    let steps: Vec<String> = sqlx::query_scalar("SELECT step FROM interactions ORDER BY step")
        .fetch_all(&f.pool)
        .await
        .unwrap();
    assert_eq!(steps, ["model:1:0", "model:2:0"]);
}

#[tokio::test]
async fn command_acknowledgement_waits_for_a_concurrent_writer_instead_of_failing_locked() {
    let f = Fixture::new().await;
    sqlx::raw_sql("CREATE TABLE loop_commands(seq INTEGER PRIMARY KEY AUTOINCREMENT,command_id TEXT NOT NULL UNIQUE,run_id TEXT NOT NULL,schema_version INTEGER NOT NULL,kind TEXT NOT NULL,payload BLOB NOT NULL,created_at INTEGER NOT NULL,acknowledged_at INTEGER)").execute(&f.pool).await.unwrap();
    assert_eq!(f.repo().acknowledge_loop_commands().await.unwrap(), 0);
    let insert="INSERT INTO loop_commands(command_id,run_id,schema_version,kind,payload,created_at) VALUES(?,'r',1,'run_status',?,0)";
    let payload = f
        .seal(&json!({"schema_version":1,"run_id":"r","kind":"run_status"}))
        .unwrap();
    sqlx::query(insert)
        .bind("first")
        .bind(&payload)
        .execute(&f.pool)
        .await
        .unwrap();
    // A writer (the API admitting a cancel) holds the write lock while the acknowledgement starts.
    let mut writer = f.pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sqlx::query(insert)
        .bind("second")
        .bind(&payload)
        .execute(&mut *writer)
        .await
        .unwrap();
    let commit = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        writer.commit().await.unwrap();
    };
    let r = f.repo();
    let (acknowledged, ()) = tokio::join!(r.acknowledge_loop_commands(), commit);
    assert_eq!(acknowledged.unwrap(), 2);
    assert_eq!(f.repo().acknowledge_loop_commands().await.unwrap(), 0);
}

/// A chat read after a clock decrypts only the runs whose view was written since, and lists
/// the window in the full read's order.
#[tokio::test]
async fn changed_runs_decrypt_only_views_written_after_the_clock() {
    let f = Fixture::new().await;
    let r = f.repo();
    // A shared reference, copied into each save's future (the fixture itself stays here).
    let fixture = &f;
    let save = |id: &'static str, at: i64| {
        let run = json!({"id":id,"session_id":"s","status":"completed","updated_at":at});
        async move {
            let mut tx = fixture.pool.begin().await.unwrap();
            fixture.repo().index_run(&mut tx, &run).await.unwrap();
            tx.commit().await.unwrap();
        }
    };
    let (instance, start) = r.run_clock().await.unwrap().unwrap();
    for (id, at) in [("a", 1), ("b", 2), ("c", 3)] {
        save(id, at).await;
    }
    let all = r.changed_runs("s", start).await.unwrap().unwrap();
    assert_eq!(all.instance, instance);
    assert_eq!(all.window, ["c", "b", "a"]);
    let ids: Vec<_> = all.views.iter().map(|view| view["id"].clone()).collect();
    assert_eq!(ids, [json!("c"), json!("b"), json!("a")]);
    // Nothing written since: no view is read.
    let idle = r.changed_runs("s", all.clock).await.unwrap().unwrap();
    assert_eq!(idle.window, all.window);
    assert!(idle.views.is_empty());
    assert_eq!(idle.clock, all.clock);
    // One run written again: only it, and it moves to the front of the window.
    save("a", 4).await;
    let one = r.changed_runs("s", all.clock).await.unwrap().unwrap();
    assert_eq!(one.window, ["a", "c", "b"]);
    assert_eq!(one.views.len(), 1);
    assert_eq!(one.views[0]["id"], "a");
    assert!(one.clock > all.clock);
    // Another chat's runs are not in the window; the newest-run read sees the same front.
    assert!(r
        .changed_runs("t", start)
        .await
        .unwrap()
        .unwrap()
        .window
        .is_empty());
    assert_eq!(r.newest_run_view("s").await.unwrap().unwrap()["id"], "a");
    assert!(r.newest_run_view("t").await.unwrap().is_none());
}

/// A conversation's live run is found by the session read even when more than the global
/// window's 200 older unfinished runs of other conversations sit ahead of it.
#[tokio::test]
async fn a_sessions_live_run_is_found_past_two_hundred_older_unfinished_runs() {
    let f = Fixture::new().await;
    let r = f.repo();
    let mut tx = f.pool.begin().await.unwrap();
    for i in 0..205 {
        let run = json!({"id":format!("old{i}"),"session_id":format!("other{}", i % 3),"status":"stopped","updated_at":i});
        r.index_run(&mut tx, &run).await.unwrap();
    }
    for run in [
        json!({"id":"done","session_id":"s","status":"completed","updated_at":300}),
        json!({"id":"live","session_id":"s","status":"running","updated_at":301}),
    ] {
        r.index_run(&mut tx, &run).await.unwrap();
    }
    tx.commit().await.unwrap();
    // The global window is full of older runs and does not reach this conversation's run.
    let global = r.active_runs().await.unwrap();
    assert_eq!(global.len(), 200);
    assert!(global.iter().all(|run| run["session_id"] != "s"));
    // The session read finds it, and only its unfinished runs.
    let mine = r.active_runs_for("s").await.unwrap();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0]["id"], "live");
    assert!(r.active_runs_for("nobody").await.unwrap().is_empty());
    // Other conversations' runs come back in admission order.
    let other: Vec<_> = r
        .active_runs_for("other1")
        .await
        .unwrap()
        .iter()
        .map(|run| run["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(other.len(), 68);
    assert_eq!(other[..2], ["old1", "old4"]);
    // Admission counts live runs only, and sees the conversation as busy.
    assert_eq!(r.admission_counts("s").await.unwrap(), (1, true));
    assert_eq!(r.admission_counts("nobody").await.unwrap(), (1, false));
    // By status, a session's live run is found behind more than 200 of its own stopped runs.
    let mut tx = f.pool.begin().await.unwrap();
    for i in 0..205 {
        let run = json!({"id":format!("mine{i}"),"session_id":"long","status":"stopped","updated_at":400});
        r.index_run(&mut tx, &run).await.unwrap();
    }
    let run = json!({"id":"long-live","session_id":"long","status":"running","updated_at":401});
    r.index_run(&mut tx, &run).await.unwrap();
    tx.commit().await.unwrap();
    let open = r.session_runs_with_status("long", &["running"]).await;
    let open = open.unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0]["id"], "long-live");
}

/// 205 stopped and 3 paused runs, then a running, a waiting and a parked run.
async fn stale_then_live(f: &Fixture) {
    let r = f.repo();
    let mut tx = f.pool.begin().await.unwrap();
    for i in 0..205 {
        let run = json!({"id":format!("old{i}"),"session_id":format!("other{}", i % 3),"status":"stopped","updated_at":i});
        r.index_run(&mut tx, &run).await.unwrap();
    }
    for i in 0..3 {
        let run = json!({"id":format!("paused{i}"),"session_id":"p","status":"paused","updated_at":250 + i});
        r.index_run(&mut tx, &run).await.unwrap();
    }
    for run in [
        json!({"id":"live","session_id":"s","status":"running","updated_at":300}),
        json!({"id":"wait","session_id":"w","status":"waiting_approval","pending":{"id":"ap1"},"updated_at":301}),
        json!({"id":"park","session_id":"k","status":"waiting_approval","parked":true,"pending":{"id":"ap2"},"updated_at":302}),
        json!({"id":"done","session_id":"s","status":"completed","updated_at":303}),
        // A parked run keeps its mark after a decision, so the index files these under
        // `parked` whatever their status.
        json!({"id":"pk-ext","session_id":"k2","status":"waiting_external","parked":true,"updated_at":304}),
        json!({"id":"pk-paused","session_id":"k3","status":"paused","parked":true,"updated_at":305}),
        json!({"id":"pk-stopped","session_id":"k4","status":"stopped","parked":true,"updated_at":306}),
        json!({"id":"pk-recovery","session_id":"k5","status":"recovery","parked":true,"updated_at":307}),
    ] {
        r.index_run(&mut tx, &run).await.unwrap();
    }
    tx.commit().await.unwrap();
}

/// The status read has no window: 208 stale runs ahead do not hide a live one.
#[tokio::test]
async fn status_read_finds_live_runs_past_two_hundred_stale_runs() {
    let f = Fixture::new().await;
    stale_then_live(&f).await;
    let r = f.repo();
    assert!(r
        .active_runs()
        .await
        .unwrap()
        .iter()
        .all(|run| run["id"] != "wait"));
    let ids = |runs: Vec<Value>| {
        runs.iter()
            .map(|run| run["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        ids(r.runs_with_status(&["waiting_approval"]).await.unwrap()),
        ["wait", "park"]
    );
    assert_eq!(
        ids(r.runs_with_status(&["running"]).await.unwrap()),
        ["live"]
    );
    assert!(r.runs_with_status(&[]).await.unwrap().is_empty());
    // Parked runs are found by their real status, and only by it.
    assert_eq!(
        ids(r.runs_with_status(&["waiting_external"]).await.unwrap()),
        ["pk-ext"]
    );
    assert_eq!(
        ids(r.runs_with_status(&["paused"]).await.unwrap()),
        ["paused0", "paused1", "paused2", "pk-paused"]
    );
    assert_eq!(
        ids(r.runs_with_status(&["recovery"]).await.unwrap()),
        ["pk-recovery"]
    );
    assert!(ids(r.runs_with_status(&["stopped"]).await.unwrap()).contains(&"pk-stopped".to_owned()));
}

/// The admission ceiling counts live runs only; a stopped run still marks its
/// conversation as having unfinished work.
#[tokio::test]
async fn admission_counts_only_live_runs() {
    let f = Fixture::new().await;
    stale_then_live(&f).await;
    let r = f.repo();
    // running, waiting, parked waiting and parked waiting_external; not the parked paused,
    // stopped or recovery runs.
    assert_eq!(r.live_run_count().await.unwrap(), 4);
    assert_eq!(r.admission_counts("other0").await.unwrap(), (4, true));
    assert_eq!(r.admission_counts("nobody").await.unwrap(), (4, false));
}

#[tokio::test]
async fn run_unfinished_reads_the_index() {
    let f = Fixture::new().await;
    stale_then_live(&f).await;
    let r = f.repo();
    assert!(r.run_unfinished("old0").await.unwrap());
    assert!(r.run_unfinished("park").await.unwrap());
    assert!(!r.run_unfinished("done").await.unwrap());
    assert!(!r.run_unfinished("unknown").await.unwrap());
}

/// Every status the code writes on a run is classified as live, waiting for the user or
/// finished. A new status missing from these lists would be hidden from approvals, the
/// shutoff and recovery again, so this fails until it is placed in one of them.
#[test]
fn every_written_run_status_is_classified() {
    use crate::repository::{FINISHED_STATUSES, LIVE_STATUSES, WAITING_STATUSES};
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut found = std::collections::BTreeSet::new();
    let mut stack: Vec<std::path::PathBuf> = [
        "crates/modules/engine/src",
        "crates/modules/chat",
        "crates/app-runs/src",
        "src",
    ]
    .iter()
    .map(|dir| root.join(dir))
    .collect();
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            stack.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            continue;
        }
        if path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for var in [
            "run", "current", "claimed", "manual", "stopped", "first", "next", "finished",
            "expired",
        ] {
            let needle = format!("{var}[\"status\"] = json!(\"");
            for (at, _) in text.match_indices(&needle) {
                let rest = &text[at + needle.len()..];
                found.insert(rest[..rest.find('"').unwrap()].to_owned());
            }
        }
    }
    assert!(
        found.contains("running") && found.contains("waiting_external"),
        "{found:?}"
    );
    let known: Vec<&str> = LIVE_STATUSES
        .iter()
        .chain(&WAITING_STATUSES)
        .chain(&FINISHED_STATUSES)
        .copied()
        .collect();
    let unclassified: Vec<_> = found
        .iter()
        .filter(|s| !known.contains(&s.as_str()))
        .collect();
    assert!(
        unclassified.is_empty(),
        "unclassified run statuses: {unclassified:?}"
    );
}

#[tokio::test]
async fn failed_or_error_stopped_runs_keep_one_notice_row_until_they_move_on() {
    let f = Fixture::new().await;
    let r = f.repo();
    for (status, error, uncertain, expected) in [
        ("failed", "Bridge reply timed out", false, 1),
        ("failed", "Bridge client offline", false, 1),
        ("failed", "boom", true, 0),
        ("stopped", "", false, 0),
        ("paused", "Provider unavailable", false, 1),
        ("running", "Retrying in 5s", false, 0),
    ] {
        let run = json!({"id":"r","session_id":"s","status":status,"error":error,"uncertain":uncertain,"updated_at":1});
        let mut tx = f.pool.begin().await.unwrap();
        r.index_run(&mut tx, &run).await.unwrap();
        tx.commit().await.unwrap();
        assert_eq!(f.count("chat").await, expected, "{status} {error}");
    }
    let mut tx = f.pool.begin().await.unwrap();
    r.index_run(
        &mut tx,
        &json!({"id":"r","session_id":"s","status":"failed","error":"late","updated_at":2}),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let role: String = sqlx::query_scalar("SELECT role FROM chat WHERE id='notice:r'")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(role, "notice");
}

#[tokio::test]
async fn a_stopped_runs_notice_says_when_the_resume_button_applies() {
    let f = Fixture::new().await;
    let r = f.repo();
    // A stopped run, and a failure marked safe to resume, offer the button; a plain failure
    // (nothing safe to re-run) keeps its notice without the key at all.
    for (status, recovery, resumable) in [
        (
            "stopped",
            serde_json::json!({"version":1,"safe_to_resume":true}),
            Some(true),
        ),
        (
            "failed",
            serde_json::json!({"version":1,"safe_to_resume":true}),
            Some(true),
        ),
        ("failed", serde_json::Value::Null, None),
    ] {
        let run = json!({"id":"r","session_id":"s","status":status,"error":"The model is unreachable",
            "provider_recovery":recovery,"uncertain":false,"updated_at":1});
        let mut tx = f.pool.begin().await.unwrap();
        r.index_run(&mut tx, &run).await.unwrap();
        tx.commit().await.unwrap();
        let raw: Vec<u8> = sqlx::query_scalar("SELECT content FROM chat WHERE id='notice:r'")
            .fetch_one(&f.pool)
            .await
            .unwrap();
        let content = f.unseal(&raw).unwrap();
        assert_eq!(
            content
                .get("resumable")
                .and_then(serde_json::Value::as_bool),
            resumable,
            "{status} recovery={recovery}"
        );
    }
}

#[tokio::test]
async fn finished_background_tasks_are_pruned_past_the_newest_kept_and_live_ones_stay() {
    let f = Fixture::new().await;
    let _run = f.initial().await;
    let kept = crate::repository::background::FINISHED_KEPT as usize;
    // One queued and one completed-but-undelivered task first: they are never pruned.
    for (id, status) in [("live", "queued"), ("undelivered", "completed")] {
        let task = json!({"id":id,"user_id":"admin","session_id":"s","status":status,"revision":0});
        assert!(f.repo().background_cas(&task, None).await.unwrap());
    }
    for n in 0..kept + 5 {
        let task = json!({"id":format!("done-{n}"),"user_id":"admin","session_id":"s","status":"failed","revision":0});
        assert!(f.repo().background_cas(&task, None).await.unwrap());
    }
    // The newest `kept` finished records remain (the last creation pruned to that number).
    assert_eq!(f.count("background_task_index").await, kept as i64 + 2);
    for gone in 0..5 {
        assert!(f
            .repo()
            .background_get(&format!("done-{gone}"))
            .await
            .unwrap()
            .is_none());
    }
    assert!(f
        .repo()
        .background_get(&format!("done-{}", kept + 4))
        .await
        .unwrap()
        .is_some());
    for id in ["live", "undelivered"] {
        assert!(f.repo().background_get(id).await.unwrap().is_some());
    }
}

#[tokio::test]
async fn recovery_reads_a_claimed_runs_lease_from_the_plain_index() {
    let f = Fixture::new().await;
    let mut run = f.initial().await;
    let r = f.repo();
    assert_eq!(
        r.run_lease("missing").await.unwrap(),
        crate::repository::RunLease::default()
    );
    assert!(r
        .claim_run(&mut run, "loop-a", "generation-a")
        .await
        .unwrap());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let lease = r.run_lease("r").await.unwrap();
    let live = vec!["loop-a".to_owned()];
    // A live claim by a live loop: recovery in another loop must leave it alone.
    assert_eq!(lease.owner.as_deref(), Some("loop-a"));
    assert!(lease.until.is_some_and(|until| until >= now + 25));
    assert!(!crate::runtime::recovery::lease_lost(&lease, now, &live));
    // Its loop is gone: taken back at once.
    assert!(crate::runtime::recovery::lease_lost(&lease, now, &[]));
    // The owner stopped renewing and the lease lapsed: recovery may take it back.
    sqlx::query("UPDATE run_index SET lease_expires_at=? WHERE id='r'")
        .bind(now - 1)
        .execute(&f.pool)
        .await
        .unwrap();
    let lease = r.run_lease("r").await.unwrap();
    assert!(crate::runtime::recovery::lease_lost(&lease, now, &live));
}

#[tokio::test]
async fn renewal_waits_out_a_long_writer_on_the_user_database_and_extends_the_lease_90_seconds() {
    let f = Fixture::new().await;
    let mut run = f.initial().await;
    let r = f.repo();
    assert!(r
        .claim_run(&mut run, "loop-a", "generation-a")
        .await
        .unwrap());
    let epoch = run["lease_epoch"].as_i64().unwrap();
    // Another run holds the user's writer longer than the shared pool's busy wait (2 s).
    let mut writer = f.pool.acquire().await.unwrap();
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *writer)
        .await
        .unwrap();
    let release = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(3)).await;
        sqlx::query("COMMIT").execute(&mut *writer).await.unwrap();
    });
    let renewed = r
        .renew_run_lease("r", "generation-a", "loop-a", epoch)
        .await;
    release.await.unwrap();
    assert!(
        renewed.unwrap(),
        "renewal must wait for the writer, not fail"
    );
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let lease = r.run_lease("r").await.unwrap();
    assert!(lease.until.is_some_and(|until| until >= now + 85));
    // A stale epoch still loses the lease.
    assert!(!r
        .renew_run_lease("r", "generation-a", "loop-a", epoch - 1)
        .await
        .unwrap());
}

/// P1: the scheduler's plain work read counts every run state the pass acts on (queued to
/// claim, paused to restore, waiting for approval or parked for auto approval and expiry) and
/// an unacknowledged loop command; running, externally waiting and finished runs and
/// acknowledged commands are not work for the pass.
#[tokio::test]
async fn scheduler_work_read_counts_each_run_state_and_pending_commands() {
    let f = Fixture::new().await;
    sqlx::raw_sql("CREATE TABLE loop_commands(seq INTEGER PRIMARY KEY AUTOINCREMENT,command_id TEXT NOT NULL UNIQUE,run_id TEXT NOT NULL,schema_version INTEGER NOT NULL,kind TEXT NOT NULL,payload BLOB NOT NULL,created_at INTEGER NOT NULL,acknowledged_at INTEGER)").execute(&f.pool).await.unwrap();
    let r = f.repo();
    assert!(!r.scheduler_has_work().await.unwrap());
    let run = json!({"id":"r","session_id":"s","status":"running","updated_at":1});
    let mut tx = f.pool.begin().await.unwrap();
    r.index_run(&mut tx, &run).await.unwrap();
    tx.commit().await.unwrap();
    for (status, work) in [
        ("running", false),
        ("waiting_external", false),
        ("completed", false),
        ("cancelled", false),
        ("failed", false),
        ("queued", true),
        ("paused", true),
        ("waiting_approval", true),
        ("parked", true),
    ] {
        sqlx::query("UPDATE run_index SET status=? WHERE id='r'")
            .bind(status)
            .execute(&f.pool)
            .await
            .unwrap();
        assert_eq!(r.scheduler_has_work().await.unwrap(), work, "{status}");
    }
    sqlx::query("UPDATE run_index SET status='running' WHERE id='r'")
        .execute(&f.pool)
        .await
        .unwrap();
    let payload = f
        .seal(&json!({"schema_version":1,"run_id":"r","kind":"run_status"}))
        .unwrap();
    sqlx::query("INSERT INTO loop_commands(command_id,run_id,schema_version,kind,payload,created_at) VALUES('c','r',1,'run_status',?,0)")
        .bind(&payload)
        .execute(&f.pool)
        .await
        .unwrap();
    assert!(r.scheduler_has_work().await.unwrap());
    assert_eq!(r.acknowledge_loop_commands().await.unwrap(), 1);
    assert!(!r.scheduler_has_work().await.unwrap());
}

/// S8: folding the history of somebody who joined keeps their folded copy in their run; the
/// owner's saved context, the chat's record and its recall segments stay as they were.
#[tokio::test]
async fn a_joined_persons_compaction_leaves_the_owners_checkpoint() {
    let f = Fixture::new().await;
    // The checkpoint cursor reads this column of the real table.
    sqlx::query("ALTER TABLE interactions ADD COLUMN seq INTEGER")
        .execute(&f.pool)
        .await
        .unwrap();
    let session = json!({"id":"s","agent_id":"shared_default","status":"active",
        "notes_front":3,"checkpoint_through":7,
        "compaction_segments":[{"segment_id":"old","item_count":1}]});
    f.document("session:s", &session).await;
    let checkpoint = json!({"session_id":"s","checkpoint_through":7,
        "checkpoint_input":[{"role":"user","content":"the owner's own"}]});
    f.document("session_checkpoint:s", &checkpoint).await;
    async fn record(f: &Fixture, key: &str) -> Value {
        let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(key)
            .fetch_one(&f.pool)
            .await
            .unwrap();
        f.unseal(&raw).unwrap()
    }
    async fn claimed(f: &Fixture, id: &str, person: &str) -> Value {
        let mut run = json!({"id":id,"session_id":"s","agent_id":"shared_default",
            "requester_user_id":person,"status":"queued","generation":"seed","lease_epoch":0,
            "run_revision":0,"input":[],"updated_at":1,"turns":0});
        let repo = f.repo();
        repo.save_run(&mut run, "run_status", &json!({}))
            .await
            .unwrap();
        assert!(repo.claim_run(&mut run, "worker", id).await.unwrap());
        run
    }
    let folded = json!([{"role":"user","content":"folded for the one who joined"}]);
    for kind in ["context_compacted", "context_reordered"] {
        let mut run = claimed(&f, &format!("joined-{kind}"), "joined-person").await;
        run["input"] = folded.clone();
        run["compactions"] = json!(1);
        run["tool_context_state"] = json!({"clock":9});
        let payload = json!({"segment_id":"theirs","merge":true});
        f.repo().save_run(&mut run, kind, &payload).await.unwrap();
        let kept = record(&f, "session:s").await;
        for field in [
            "notes_front",
            "checkpoint_through",
            "compaction_segments",
            "tool_context_state",
        ] {
            assert_eq!(kept[field], session[field], "{kind} {field}");
        }
        assert_eq!(
            record(&f, "session_checkpoint:s").await,
            checkpoint,
            "{kind}"
        );
        let segments = f.docs().await;
        assert!(
            segments
                .iter()
                .all(|(key, _)| !key.starts_with("compaction_segment:")),
            "{kind}"
        );
        let id = run["id"].as_str().unwrap();
        let saved = f.repo().read_run(id).await.unwrap().unwrap();
        assert_eq!(saved["input"], folded, "{kind}");
    }
    // The same save of the owner's own run does replace it.
    let mut run = claimed(&f, "owners", "admin").await;
    run["input"] = json!([{"role":"user","content":"reordered"}]);
    f.repo()
        .save_run(&mut run, "context_reordered", &json!({}))
        .await
        .unwrap();
    assert_eq!(
        record(&f, "session_checkpoint:s").await["checkpoint_input"],
        run["input"]
    );
    assert_eq!(record(&f, "session:s").await["notes_front"], 4);
}

#[tokio::test]
async fn a_new_run_clears_the_manual_settled_mark() {
    let f = Fixture::new().await;
    let mut run = f.initial().await;
    let write_session = |value: Value| {
        let f = &f;
        async move {
            sqlx::query("UPDATE docs SET value=? WHERE key='session:s'")
                .bind(f.seal(&value).unwrap())
                .execute(&f.pool)
                .await
                .unwrap();
        }
    };
    let read_session = || {
        let f = &f;
        async move {
            let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='session:s'")
                .fetch_one(&f.pool)
                .await
                .unwrap();
            f.unseal(&raw).unwrap()
        }
    };
    // The person settled the session while this run was live: its own saves keep the mark.
    write_session(
        json!({"id":"s","agent_id":"shared_default","status":"active",
        "settled":true,"settled_run_id":"r"}),
    )
    .await;
    run["turns"] = json!(1);
    f.repo()
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    assert_eq!(read_session().await["settled"], true);
    // A new run clears it as soon as it starts.
    let mut next = json!({"id":"r2","session_id":"s","agent_id":"shared_default",
        "requester_user_id":"admin","status":"queued","generation":"g2","lease_epoch":0,
        "run_revision":0,"input":[],"updated_at":2,"turns":0});
    f.repo()
        .save_run(&mut next, "run_status", &json!({}))
        .await
        .unwrap();
    assert_eq!(read_session().await["settled"], false);
    assert!(read_session().await["settled_run_id"].is_null());
    // Settling a live run and finishing it: the run's written flag clears the mark too.
    write_session(
        json!({"id":"s","agent_id":"shared_default","status":"active",
        "settled":true,"settled_run_id":"r2"}),
    )
    .await;
    next["status"] = json!("completed");
    next["closing"] = json!({"flag":"complete","notification":"Done"});
    next["turns"] = json!(1);
    f.repo()
        .save_run(&mut next, "run_status", &json!({}))
        .await
        .unwrap();
    let session = read_session().await;
    assert_eq!(session["settled"], false);
    assert_eq!(session["flag"], "complete");
    assert_eq!(session["flag_run_id"], "r2");
}

#[tokio::test]
async fn a_late_closing_status_keeps_a_mark_settled_after_the_run_finished() {
    let f = Fixture::new().await;
    let mut run = f.initial().await;
    let write_session = |value: Value| {
        let f = &f;
        async move {
            sqlx::query("UPDATE docs SET value=? WHERE key='session:s'")
                .bind(f.seal(&value).unwrap())
                .execute(&f.pool)
                .await
                .unwrap();
        }
    };
    let read_session = || {
        let f = &f;
        async move {
            let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='session:s'")
                .fetch_one(&f.pool)
                .await
                .unwrap();
            f.unseal(&raw).unwrap()
        }
    };
    // The run has finished; only its status note is still pending.
    run["status"] = json!("completed");
    run["closing_pending"] = json!({"flag":"complete"});
    run["turns"] = json!(1);
    f.repo()
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    let pending = read_session().await;
    assert_eq!(pending["flag"], "complete");
    assert_eq!(pending["notification_pending"], true);
    // The person settles the finished session: no run is unfinished, so settled_run_id is null.
    let mut settled = read_session().await;
    settled["settled"] = json!(true);
    settled["settled_run_id"] = Value::Null;
    write_session(settled).await;
    // The background status call answers later for the same run: its flag and note update,
    // but the settled mark stays because nothing ran after the person settled it.
    run["closing"] = json!({"flag":"waiting","notification":"Build running","fallback":false});
    run["closing_late"] = json!(true);
    run.as_object_mut().unwrap().remove("closing_pending");
    f.repo()
        .save_run(&mut run, "closing_status", &json!({}))
        .await
        .unwrap();
    let session = read_session().await;
    assert_eq!(session["settled"], true);
    assert!(session["settled_run_id"].is_null());
    assert_eq!(session["flag"], "waiting");
    assert_eq!(session["notification"], "Build running");
    assert_eq!(session["flag_run_id"], "r");
    assert_eq!(session["notification_pending"], false);
}

#[tokio::test]
async fn a_live_settled_mark_clears_when_its_run_finishes_and_stays_cleared_on_late_status() {
    let f = Fixture::new().await;
    let mut run = f.initial().await;
    let write_session = |value: Value| {
        let f = &f;
        async move {
            sqlx::query("UPDATE docs SET value=? WHERE key='session:s'")
                .bind(f.seal(&value).unwrap())
                .execute(&f.pool)
                .await
                .unwrap();
        }
    };
    let read_session = || {
        let f = &f;
        async move {
            let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='session:s'")
                .fetch_one(&f.pool)
                .await
                .unwrap();
            f.unseal(&raw).unwrap()
        }
    };
    // The person settled the session while this run was live.
    let mut live = read_session().await;
    live["settled"] = json!(true);
    live["settled_run_id"] = json!("r");
    write_session(live).await;
    // The run finishes with its status note pending: its own result clears the mark once.
    run["status"] = json!("completed");
    run["closing_pending"] = json!({"flag":"complete"});
    run["turns"] = json!(1);
    f.repo()
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    let session = read_session().await;
    assert_eq!(session["settled"], false);
    assert!(session["settled_run_id"].is_null());
    assert_eq!(session["flag"], "complete");
    assert_eq!(session["notification_pending"], true);
    // The late status arrives for the same run: flag and note update; the mark stays cleared.
    run["closing"] = json!({"flag":"waiting","notification":"Build running","fallback":false});
    run["closing_late"] = json!(true);
    run.as_object_mut().unwrap().remove("closing_pending");
    f.repo()
        .save_run(&mut run, "closing_status", &json!({}))
        .await
        .unwrap();
    let session = read_session().await;
    assert_eq!(session["settled"], false);
    assert!(session["settled_run_id"].is_null());
    assert_eq!(session["flag"], "waiting");
    assert_eq!(session["notification"], "Build running");
}
