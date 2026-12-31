//! Real-file and real-SQLite tests for the storage primitives.
use crate::{
    codec::{self, AgentCipher, Codec},
    docs, migration, pool, recovery,
    routing::{self, Plane, Planes},
    settings, ScopedCodec,
};
use anyhow::Result;
use serde_json::{json, Value};
use std::{os::unix::fs::PermissionsExt, path::Path};

/// A bound handle: installation codec, account identity and optional agent key.
struct Handle {
    codec: Codec,
    root: std::path::PathBuf,
    user: &'static str,
    agent: Option<(String, AgentCipher)>,
}
impl ScopedCodec for Handle {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        self.codec.seal(value)
    }
    fn unseal(&self, data: &[u8]) -> Result<Value> {
        if codec::is_agent_envelope(data) {
            let (id, cipher) = self
                .agent
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("Agent key unavailable"))?;
            return cipher.unseal(id, data);
        }
        self.codec.unseal(data)
    }
    fn encode_user_record(&self, value: &Value) -> Result<Vec<u8>> {
        self.codec.encode_user_record(&self.root, self.user, value)
    }
}

fn handle(root: &Path, user: &'static str) -> Handle {
    Handle {
        codec: Codec::open(root).unwrap(),
        root: root.to_owned(),
        user,
        agent: None,
    }
}

fn write_settings(root: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(root.join("config")).unwrap();
    std::fs::write(root.join("config/storage-settings.json"), bytes).unwrap();
}

#[test]
fn installation_key_is_private_stable_and_never_replaced_for_existing_data() {
    let root = tempfile::tempdir().unwrap();
    let key = codec::load_or_create_key(root.path()).unwrap();
    assert_eq!(key.len(), 32);
    let mode = std::fs::metadata(root.path().join("encryption.key"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
    assert_eq!(
        codec::load_or_create_key(root.path()).unwrap().expose(),
        key.expose()
    );
    std::fs::remove_file(root.path().join("encryption.key")).unwrap();
    std::fs::create_dir_all(root.path().join("db")).unwrap();
    std::fs::write(root.path().join("db/app.db"), b"").unwrap();
    assert!(codec::load_or_create_key(root.path()).is_err());
    assert!(!root.path().join("encryption.key").exists());
    std::fs::write(root.path().join("encryption.key"), [0u8; 16]).unwrap();
    assert!(codec::load_or_create_key(root.path()).is_err());
}

/// The installation key is returned in the wiping holder (`SecretBytes` wipes on drop; its own
/// test in `webagent-platform` checks every byte through a drop hook), and the AES type that
/// holds every expanded key (installation, agent and model ciphers) wipes its round keys on drop.
#[test]
fn loaded_keys_and_key_schedules_are_wiped_on_drop() {
    use webagent_platform::secret::{wipes_on_drop, SecretBytes};
    let root = tempfile::tempdir().unwrap();
    let key: SecretBytes = codec::load_or_create_key(root.path()).unwrap();
    assert_eq!(key.len(), 32);
    wipes_on_drop::<SecretBytes>();
    wipes_on_drop::<aes::Aes256>();
}

#[test]
fn sealed_records_round_trip_and_reject_tampering() {
    let root = tempfile::tempdir().unwrap();
    let codec = Codec::open(root.path()).unwrap();
    let value = json!({"note":"storage-fixture","n":[1,2,3]});
    let mut sealed = codec.seal(&value).unwrap();
    assert!(!String::from_utf8_lossy(&sealed).contains("storage-fixture"));
    assert_eq!(codec.unseal(&sealed).unwrap(), value);
    let last = sealed.len() - 1;
    sealed[last] ^= 1;
    assert!(codec.unseal(&sealed).is_err());
    assert!(codec.unseal(&[1, 2, 3]).is_err());
    let other = Codec::new(&[7u8; 32]).unwrap();
    assert!(other.unseal(&codec.seal(&value).unwrap()).is_err());
}

#[test]
fn administrator_plaintext_records_with_inexact_floats_authenticate() {
    let root = tempfile::tempdir().unwrap();
    let admin = handle(root.path(), "admin");
    write_settings(
        root.path(),
        br#"{"admin_database_encryption":{"enabled":false}}"#,
    );
    // 84.5 * 0.18: a tool result whose shortest form the fast float parser rounds.
    let value = json!({"result": 84.5 * 0.18, "cost": 0.0});
    let plain = admin.encode_user_record(&value).unwrap();
    assert_eq!(admin.unseal(&plain).unwrap(), value);
}

#[test]
fn administrator_plaintext_policy_follows_app_settings() {
    let root = tempfile::tempdir().unwrap();
    let admin = handle(root.path(), "admin");
    let user = handle(root.path(), "someone");
    let value = json!({"text":"plaintext-policy-fixture"});
    // Missing settings keep encryption on.
    assert!(
        !String::from_utf8_lossy(&admin.encode_user_record(&value).unwrap())
            .contains("plaintext-policy-fixture")
    );
    write_settings(
        root.path(),
        br#"{"admin_database_encryption":{"enabled":false}}"#,
    );
    let plain = admin.encode_user_record(&value).unwrap();
    let envelope: Value = serde_json::from_slice(&plain).unwrap();
    assert_eq!(envelope["format"], "v3-admin-plaintext-v1");
    assert_eq!(envelope["value"], value);
    assert_eq!(admin.unseal(&plain).unwrap(), value);
    // Other accounts and master sealing stay encrypted under the same policy.
    assert!(
        !String::from_utf8_lossy(&user.encode_user_record(&value).unwrap())
            .contains("plaintext-policy-fixture")
    );
    assert!(
        !String::from_utf8_lossy(&admin.seal(&value).unwrap()).contains("plaintext-policy-fixture")
    );
    // The authentication tag binds the visible value.
    let mut forged = envelope.clone();
    forged["value"] = json!({"text":"changed"});
    assert!(admin.unseal(&serde_json::to_vec(&forged).unwrap()).is_err());
    assert!(Codec::new(&[9u8; 32]).unwrap().unseal(&plain).is_err());
    write_settings(
        root.path(),
        br#"{"admin_database_encryption":{"enabled":true}}"#,
    );
    let sealed = admin.encode_user_record(&value).unwrap();
    assert!(serde_json::from_slice::<Value>(&sealed).is_err());
    assert_eq!(
        admin.unseal(&plain).unwrap(),
        value,
        "existing plaintext records stay readable"
    );
    write_settings(
        root.path(),
        br#"{"admin_database_encryption":{"enabled":"false"}}"#,
    );
    assert!(admin.encode_user_record(&value).is_err());
    assert!(Codec::open(root.path()).is_err());
    write_settings(root.path(), b"[]");
    assert!(settings::read_settings(root.path()).is_err());
}

#[test]
fn agent_envelopes_bind_key_and_identity() {
    let first = AgentCipher::new(&[1u8; 32]).unwrap();
    let second = AgentCipher::new(&[2u8; 32]).unwrap();
    let value = json!({"setting":"agent-fixture"});
    let sealed = first.seal("alpha", &value).unwrap();
    assert!(codec::is_agent_envelope(&sealed));
    assert_eq!(first.unseal("alpha", &sealed).unwrap(), value);
    assert!(first.unseal("beta", &sealed).is_err());
    assert!(second.unseal("alpha", &sealed).is_err());
    assert!(first.unseal("alpha", b"WAAGENT1short").is_err());
}

async fn agent_pool(root: &Path, id: &str) -> sqlx::SqlitePool {
    let pool = pool::open_pool(
        &root.join("agent_data").join(id).join(format!("{id}.db")),
        false,
        false,
    )
    .await
    .unwrap();
    sqlx::raw_sql("CREATE TABLE IF NOT EXISTS agents(id TEXT PRIMARY KEY,metadata BLOB NOT NULL,revision INTEGER NOT NULL)").execute(&pool).await.unwrap();
    pool
}

#[tokio::test]
async fn agent_key_is_created_once_converts_records_and_fails_closed() {
    let root = tempfile::tempdir().unwrap();
    let codec = Codec::open(root.path()).unwrap();
    let pool = agent_pool(root.path(), "alpha").await;
    let metadata = json!({"owner_id":"admin"});
    sqlx::query("INSERT INTO agents VALUES('alpha',?,1)")
        .bind(codec.seal(&metadata).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO docs VALUES('agent:alpha:setting',?)")
        .bind(codec.seal(&json!(1)).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    let cipher = codec::initialize_agent_key(&pool, &codec, "alpha")
        .await
        .unwrap();
    let stored: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(cipher.unseal("alpha", &stored).unwrap(), metadata);
    let doc: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='agent:alpha:setting'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(cipher.unseal("alpha", &doc).unwrap(), json!(1));
    // Reopen loads the same key and leaves converted rows unchanged.
    let again = codec::initialize_agent_key(&pool, &codec, "alpha")
        .await
        .unwrap();
    assert_eq!(again.unseal("alpha", &stored).unwrap(), metadata);
    let after: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(after, stored);
    // Another agent's database gets its own key.
    let beta_pool = agent_pool(root.path(), "beta").await;
    sqlx::query("INSERT INTO agents VALUES('beta',?,1)")
        .bind(codec.seal(&metadata).unwrap())
        .execute(&beta_pool)
        .await
        .unwrap();
    let beta = codec::initialize_agent_key(&beta_pool, &codec, "beta")
        .await
        .unwrap();
    assert!(beta.unseal("alpha", &stored).is_err());
    // A key envelope naming another agent is rejected.
    assert!(codec::initialize_agent_key(&beta_pool, &codec, "alpha")
        .await
        .is_err());
    // A converted database without its envelope never gets a replacement key.
    sqlx::query("DELETE FROM agent_key_envelopes")
        .execute(&pool)
        .await
        .unwrap();
    assert!(codec::initialize_agent_key(&pool, &codec, "alpha")
        .await
        .is_err());
    let unchanged: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(unchanged, stored);
}

#[tokio::test]
async fn pools_create_plane_schema_with_profile_permissions() {
    let root = tempfile::tempdir().unwrap();
    let admin = pool::open_pool(&root.path().join("user_data/admin/admin.db"), true, true)
        .await
        .unwrap();
    let private = pool::open_pool(&root.path().join("user_data/u1/u1.db"), true, true)
        .await
        .unwrap();
    let app = pool::open_pool(&root.path().join("db/app.db"), true, false)
        .await
        .unwrap();
    let mode = |p: &str| {
        std::fs::metadata(root.path().join(p))
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    };
    assert_eq!(mode("user_data/admin"), 0o770);
    assert_eq!(mode("user_data/admin/admin.db"), 0o660);
    assert_eq!(mode("user_data/u1"), 0o700);
    assert_eq!(mode("user_data/u1/u1.db"), 0o600);
    let tables = |pool: sqlx::SqlitePool| async move {
        sqlx::query_scalar::<_, String>("SELECT name FROM sqlite_master WHERE type='table'")
            .fetch_all(&pool)
            .await
            .unwrap()
    };
    let user_tables = tables(private.clone()).await;
    for table in [
        "docs",
        "events",
        "run_index",
        "interactions",
        "chat",
        "loop_commands",
        "recovery_input",
        "action_index",
    ] {
        assert!(user_tables.iter().any(|t| t == table), "{table}");
    }
    assert!(!user_tables.iter().any(|t| t == "loop_members"));
    let app_tables = tables(app.clone()).await;
    assert!(
        app_tables.iter().any(|t| t == "loop_members")
            && !app_tables.iter().any(|t| t == "loop_heartbeat")
            && !app_tables.iter().any(|t| t == "run_index")
    );
    let columns: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_table_info('run_index')")
            .fetch_all(&admin)
            .await
            .unwrap();
    for column in [
        "enqueue_seq",
        "lease_epoch",
        "lease_owner",
        "lease_expires_at",
    ] {
        assert!(columns.iter().any(|c| c == column));
    }
    // The run-end counter statement writes every `TOOL_USE_COUNTERS` column.
    let tool_use: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_table_info('tool_use')")
            .fetch_all(&private)
            .await
            .unwrap();
    for column in crate::tool_use::TOOL_USE_COUNTERS {
        assert!(tool_use.iter().any(|c| c == column), "{column}");
    }
    assert!(app_tables.iter().any(|t| t == "tool_use_people"));
    assert!(user_tables.iter().any(|t| t == "tool_use_days"));
    // Reopening an existing database is idempotent.
    drop(admin);
    pool::open_pool(&root.path().join("user_data/admin/admin.db"), true, true)
        .await
        .unwrap();
}

#[test]
fn connected_user_bound_is_validated() {
    let read = |text: &str| {
        settings::parse(text.as_bytes()).map(|v| settings::max_connected_users(&v).unwrap())
    };
    assert_eq!(read("{}").unwrap(), pool::DEFAULT_MAX_CONNECTED_USERS);
    assert_eq!(
        read(r#"{"user_database_pools":{"max_connected":40}}"#).unwrap(),
        40
    );
    for bad in [
        r#"{"user_database_pools":{"max_connected":2}}"#,
        r#"{"user_database_pools":{"max_connected":"9"}}"#,
    ] {
        assert!(read(bad).is_err(), "{bad}");
    }
}

#[tokio::test]
async fn user_plane_registry_keeps_active_and_admin_handles() {
    let root = tempfile::tempdir().unwrap();
    let pool = pool::open_pool(&root.path().join("db/app.db"), false, false)
        .await
        .unwrap();
    let mut states = std::collections::HashMap::new();
    for i in 0..pool::MAX_USER_PLANES {
        states.insert(format!("u{i}"), pool::UserPlane::new(pool.clone()));
    }
    states.insert("admin".into(), pool::UserPlane::new(pool.clone()));
    let active = states["u7"].clone();
    pool::retain_active_users(&mut states);
    // Only idle entries go, and only down to three quarters of the limit.
    assert_eq!(states.len(), pool::MAX_USER_PLANES * 3 / 4);
    assert!(states.contains_key("admin") && states.contains_key("u7"));
    drop(active);
    let mut few = std::collections::HashMap::from([("u1".to_string(), pool::UserPlane::new(pool))]);
    pool::retain_active_users(&mut few);
    assert_eq!(few.len(), 1, "below the bound nothing is evicted");
}

#[test]
fn namespaces_route_to_their_authority_and_views_are_agent_bound() {
    for (key, plane) in [
        ("agent:alpha:model", Plane::Agent),
        ("agent_abilities:alpha", Plane::Agent),
        ("session:s1", Plane::User),
        ("run:r1", Plane::User),
        ("attachment_quota", Plane::User),
        ("core_vault:x", Plane::User),
        ("followup_queue:s1", Plane::User),
        ("session_projection:s1", Plane::User),
        ("model_selection:catalog:v1", Plane::Models),
        ("storage:split_migrated", Plane::Application),
        ("agent_directory", Plane::Application),
    ] {
        assert_eq!(routing::plane_for(key), plane, "{key}");
    }
    assert!(routing::validate_agent_doc_key("alpha", "agent:alpha").is_ok());
    assert!(routing::validate_agent_doc_key("alpha", "agent:alpha:model").is_ok());
    assert!(routing::validate_agent_doc_key("alpha", "agent:alphabet:model").is_err());
    assert!(routing::validate_agent_doc_key("alpha", "agent:beta:model").is_err());
    assert!(routing::validate_agent_doc_key("alpha", "agent_abilities:beta").is_err());
    assert!(routing::validate_agent_doc_key("alpha", "session:s1").is_ok());
    assert!(
        routing::always_sealed("module_state:x")
            && routing::always_sealed("session_context_assets:s")
            && routing::always_sealed("core_webhook_setup:x")
            && !routing::always_sealed("session:s")
    );
}

#[tokio::test]
async fn documents_and_events_use_raw_plane_sql() {
    let root = tempfile::tempdir().unwrap();
    let pool = pool::open_pool(&root.path().join("user_data/admin/admin.db"), true, true)
        .await
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    docs::upsert(&mut tx, "memory:a", b"one").await.unwrap();
    docs::upsert(&mut tx, "memory:a", b"two").await.unwrap();
    docs::upsert(&mut tx, "memory:b", b"three").await.unwrap();
    docs::upsert(&mut tx, "other:c", b"four").await.unwrap();
    assert_eq!(
        docs::read(&mut tx, "memory:a").await.unwrap(),
        Some(b"two".to_vec())
    );
    assert_eq!(
        docs::scan(&mut tx, "memory:").await.unwrap(),
        vec![b"two".to_vec(), b"three".to_vec()]
    );
    sqlx::query("INSERT INTO recovery_input VALUES('r1',0,x'00')")
        .execute(&mut *tx)
        .await
        .unwrap();
    docs::upsert(&mut tx, "run:r1", b"run").await.unwrap();
    docs::remove(&mut tx, "run:r1").await.unwrap();
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM recovery_input")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(rows, 0);
    assert!(docs::read(&mut tx, "run:r1").await.unwrap().is_none());
    tx.rollback().await.unwrap();
    let mut connection = pool.acquire().await.unwrap();
    assert!(
        docs::read(&mut connection, "memory:a")
            .await
            .unwrap()
            .is_none(),
        "uncommitted writes roll back"
    );
    drop(connection);
    for i in 0..205 {
        docs::append_event(&pool, "s1", "k", format!("{i}").as_bytes())
            .await
            .unwrap();
    }
    docs::append_event(&pool, "s2", "k", b"x").await.unwrap();
    let page = docs::session_events(&pool, "s1", 0).await.unwrap();
    assert_eq!(page.len(), 200);
    let rest = docs::session_events(&pool, "s1", page.last().unwrap().0)
        .await
        .unwrap();
    assert_eq!(rest.len(), 5);
    assert!(rest.iter().all(|(_, kind, _)| kind == "k"));
}

/// Only the newest progress update per run stays in both event logs; other events stay.
#[tokio::test]
async fn progress_updates_keep_only_the_newest_per_run() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("user_data/admin/admin.db");
    let pool = pool::open_pool(&path, true, true).await.unwrap();
    // Reopening an existing database leaves the added column and triggers in place.
    let pool = {
        pool.close().await;
        pool::open_pool(&path, true, true).await.unwrap()
    };
    for (run, payload) in [("a", "1"), ("b", "2"), ("a", "3"), ("x", "4")] {
        sqlx::query(
            "INSERT INTO events(session_id,kind,payload,run_id) VALUES('s','run_status',?,?)",
        )
        .bind(payload.as_bytes())
        .bind(run)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO loop_events(run_id,schema_version,kind,payload,created_at) VALUES(?,1,'run_status',?,0)")
            .bind(run)
            .bind(payload.as_bytes())
            .execute(&pool)
            .await
            .unwrap();
    }
    docs::append_event(&pool, "s", "session_updated", b"5")
        .await
        .unwrap();
    sqlx::query("INSERT INTO loop_events(run_id,schema_version,kind,payload,created_at) VALUES('a',1,'claimed',x'00',0)")
        .execute(&pool)
        .await
        .unwrap();
    let events: Vec<Vec<u8>> = sqlx::query_scalar("SELECT payload FROM events ORDER BY seq")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(
        events,
        [b"2".to_vec(), b"3".to_vec(), b"4".to_vec(), b"5".to_vec()]
    );
    let loop_kinds: Vec<(String, String)> =
        sqlx::query_as("SELECT run_id,kind FROM loop_events ORDER BY seq")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        loop_kinds,
        [
            ("b".into(), "run_status".into()),
            ("a".into(), "run_status".into()),
            ("x".into(), "run_status".into()),
            ("a".into(), "claimed".into()),
        ]
    );
}

/// LONG-CHATS stage 0: saves and reads move the run-input counters. The counters are process
/// wide and other tests run beside this one, so each is checked to have moved by at least this
/// test's own share.
#[tokio::test]
async fn run_input_counters_count_saves_edits_and_reads() {
    let root = tempfile::tempdir().unwrap();
    let handle = handle(root.path(), "admin");
    let pool = pool::open_pool(&root.path().join("user_data/admin/admin.db"), true, true)
        .await
        .unwrap();
    let save = |run: Value| {
        let pool = pool.clone();
        let handle = &handle;
        async move {
            let mut tx = pool.begin().await.unwrap();
            let metadata = recovery::save_run_input(&mut tx, handle, "run:c1", &run)
                .await
                .unwrap();
            docs::upsert(&mut tx, "run:c1", &handle.seal(&metadata).unwrap())
                .await
                .unwrap();
            tx.commit().await.unwrap();
        }
    };
    let counter = |name: &str| recovery::run_input_counters()[name].as_u64().unwrap();
    let names = [
        "saves_first",
        "saves_unproven",
        "rows_appended",
        "rows_replaced",
        "saves_with_edits",
        "rows_deleted",
        "full_reads",
        "full_read_rows",
    ];
    let before: Vec<u64> = names.iter().map(|name| counter(name)).collect();
    let items = |texts: &[&str]| {
        texts
            .iter()
            .map(|text| json!({"role":"user","content":text}))
            .collect::<Vec<_>>()
    };
    save(json!({"id":"c1","status":"running","input":items(&["a", "b", "c"])})).await;
    let mut tx = pool.begin().await.unwrap();
    let raw = docs::read(&mut tx, "run:c1").await.unwrap().unwrap();
    recovery::read_document(&mut tx, &handle, &raw)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    // An edit in the middle (b to B) and one appended item, then a cut back to two items.
    save(json!({"id":"c1","status":"running","input":items(&["a", "B", "c", "d"])})).await;
    save(json!({"id":"c1","status":"running","input":items(&["a", "B"])})).await;
    let moved: Vec<u64> = names
        .iter()
        .zip(&before)
        .map(|(name, at)| counter(name) - at)
        .collect();
    // first save, re-read saves, 3+1 appended, 1 replaced, 1 save with an edit plus the cut,
    // 2 rows cut, one full read of 3 rows.
    for (name, (got, least)) in names.iter().zip(moved.iter().zip([1, 2, 4, 1, 2, 2, 1, 3])) {
        assert!(
            *got >= least,
            "{name} moved {got}, expected at least {least}"
        );
    }
    assert!(counter("manifest_items_max") >= 4);
}

#[tokio::test]
async fn recovery_input_round_trips_reuses_ciphertext_and_detects_tampering() {
    let root = tempfile::tempdir().unwrap();
    let handle = handle(root.path(), "admin");
    let pool = pool::open_pool(&root.path().join("user_data/admin/admin.db"), true, true)
        .await
        .unwrap();
    let save = |run: Value| {
        let pool = pool.clone();
        let handle = &handle;
        async move {
            let mut tx = pool.begin().await.unwrap();
            let metadata = recovery::save_run_input(&mut tx, handle, "run:r1", &run)
                .await
                .unwrap();
            assert!(metadata.get("input").is_none());
            docs::upsert(&mut tx, "run:r1", &handle.seal(&metadata).unwrap())
                .await
                .unwrap();
            tx.commit().await.unwrap();
        }
    };
    let read = || {
        let pool = pool.clone();
        let handle = &handle;
        async move {
            let mut tx = pool.begin().await.unwrap();
            let raw = docs::read(&mut tx, "run:r1").await.unwrap().unwrap();
            recovery::read_document(&mut tx, handle, &raw).await
        }
    };
    let items = |n: usize| {
        (0..n)
            .map(|i| json!({"role":"user","content":format!("item {i}")}))
            .collect::<Vec<_>>()
    };
    let run = json!({"id":"r1","status":"running","input":items(3)});
    save(run.clone()).await;
    assert_eq!(read().await.unwrap(), run);
    let before: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT item FROM recovery_input ORDER BY ordinal")
            .fetch_all(&pool)
            .await
            .unwrap();
    let mut appended = run.clone();
    appended["input"] = json!(items(4));
    save(appended.clone()).await;
    let after: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT item FROM recovery_input ORDER BY ordinal")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        &after[..3],
        &before[..],
        "unchanged items keep their ciphertext"
    );
    assert_eq!(read().await.unwrap(), appended);
    let mut truncated = run.clone();
    truncated["input"] = json!(items(1));
    save(truncated.clone()).await;
    assert_eq!(read().await.unwrap(), truncated);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM recovery_input")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
    // A substituted (validly sealed) row no longer matches the sealed manifest.
    sqlx::query("UPDATE recovery_input SET item=? WHERE ordinal=0")
        .bind(handle.seal(&json!("swapped")).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    assert!(read().await.is_err());
    sqlx::query("DELETE FROM recovery_input")
        .execute(&pool)
        .await
        .unwrap();
    assert!(read().await.is_err(), "missing rows are corruption");
    let mut tx = pool.begin().await.unwrap();
    assert!(
        recovery::save_run_input(&mut tx, &handle, "run:other", &run)
            .await
            .is_err()
    );
    assert_eq!(
        recovery::recovery_item_digest(&run).unwrap(),
        recovery::recovery_digest(&serde_json::to_vec(&run).unwrap())
    );
}

#[tokio::test]
async fn legacy_runtime_database_splits_into_planes_once() {
    let root = tempfile::tempdir().unwrap();
    let handle = handle(root.path(), "admin");
    let legacy = pool::open_pool(&root.path().join("runtime.sqlite"), true, true)
        .await
        .unwrap();
    let session = json!({"id":"s1","context":[{"role":"user","content":"hi"}],"messages":[{"role":"user","content":"hi","run_id":"r1","created_at":5}]});
    for (key, value) in [
        ("session:s1", session.clone()),
        ("agent:shared_default:model", json!({"model":"m"})),
        ("auth:x", json!({"a":1})),
    ] {
        sqlx::query("INSERT INTO docs VALUES(?,?)")
            .bind(key)
            .bind(handle.seal(&value).unwrap())
            .execute(&legacy)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO events(seq,session_id,kind,payload) VALUES(7,'s1','message',?)")
        .bind(handle.seal(&json!({"e":1})).unwrap())
        .execute(&legacy)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO run_index(id,session_id,status,updated_at) VALUES('r1','s1','completed',9)",
    )
    .execute(&legacy)
    .await
    .unwrap();
    legacy.close().await;
    let app = pool::open_pool(&root.path().join("db/app.db"), true, false)
        .await
        .unwrap();
    let user = pool::open_pool(&root.path().join("user_data/admin/admin.db"), true, true)
        .await
        .unwrap();
    let agent = pool::open_pool(
        &root
            .path()
            .join("agent_data/shared_default/shared_default.db"),
        false,
        false,
    )
    .await
    .unwrap();
    let planes = Planes {
        application: &app,
        user: &user,
        agent: &agent,
        models: &app,
    };
    migration::migrate_legacy_split(root.path(), planes, &handle, false)
        .await
        .unwrap();
    let get = |pool: &sqlx::SqlitePool, key: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                .bind(key)
                .fetch_optional(&pool)
                .await
                .unwrap()
        }
    };
    let migrated = handle
        .unseal(&get(&user, "session:s1").await.unwrap())
        .unwrap();
    assert_eq!(migrated["checkpoint_input"], session["context"]);
    assert!(
        get(&agent, "agent:shared_default:model").await.is_some()
            && get(&app, "auth:x").await.is_some()
    );
    assert!(get(&app, "session:s1").await.is_none());
    let chat: Vec<u8> = sqlx::query_scalar("SELECT content FROM chat WHERE id='legacy:s1:0'")
        .fetch_one(&user)
        .await
        .unwrap();
    assert_eq!(handle.unseal(&chat).unwrap(), json!("hi"));
    let seq: i64 = sqlx::query_scalar("SELECT seq FROM events WHERE session_id='s1'")
        .fetch_one(&user)
        .await
        .unwrap();
    assert_eq!(seq, 7);
    let status: String = sqlx::query_scalar("SELECT status FROM run_index WHERE id='r1'")
        .fetch_one(&user)
        .await
        .unwrap();
    assert_eq!(status, "completed");
    assert_eq!(
        handle
            .unseal(&get(&app, "storage:split_migrated").await.unwrap())
            .unwrap(),
        json!({"version":2})
    );
    // The completed marker makes a rerun a no-op, even after a conflicting edit.
    sqlx::query("UPDATE docs SET value=? WHERE key='session:s1'")
        .bind(handle.seal(&json!({"changed":true})).unwrap())
        .execute(&user)
        .await
        .unwrap();
    migration::migrate_legacy_split(root.path(), planes, &handle, false)
        .await
        .unwrap();
    // Without the marker the conflicting destination is rejected rather than overwritten.
    sqlx::query("DELETE FROM docs WHERE key='storage:split_migrated'")
        .execute(&app)
        .await
        .unwrap();
    assert!(
        migration::migrate_legacy_split(root.path(), planes, &handle, false)
            .await
            .is_err()
    );
    assert_eq!(
        handle
            .unseal(&get(&user, "session:s1").await.unwrap())
            .unwrap(),
        json!({"changed":true})
    );
}

#[tokio::test]
async fn chat_rebuild_admits_notices_and_keeps_rows_and_seq_counter() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("user_data/admin/admin.db");
    let old = pool::open_pool(&path, true, true).await.unwrap();
    // Recreate the pre-notice table shape; seq 3 was used and then removed (undo).
    sqlx::raw_sql("DROP TABLE chat;
        CREATE TABLE chat(seq INTEGER PRIMARY KEY AUTOINCREMENT,id TEXT NOT NULL UNIQUE,session_id TEXT NOT NULL,run_id TEXT NOT NULL,role TEXT NOT NULL CHECK(role IN ('user','assistant')),content BLOB NOT NULL,created_at INTEGER NOT NULL,terminal_run_id TEXT UNIQUE);
        INSERT INTO chat(seq,id,session_id,run_id,role,content,created_at) VALUES(1,'user:r','s','r','user',x'00',1),(2,'assistant:r','s','r','assistant',x'00',1),(3,'user:r2','s','r2','user',x'00',1);
        DELETE FROM chat WHERE seq=3;")
        .execute(&old)
        .await
        .unwrap();
    assert!(sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES('notice:r','s','r','notice',x'00',1)").execute(&old).await.is_err());
    old.close().await;
    let pool = pool::open_pool(&path, true, true).await.unwrap();
    let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM chat ORDER BY seq")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(ids, ["user:r", "assistant:r"]);
    sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES('notice:r','s','r','notice',x'00',1)").execute(&pool).await.unwrap();
    let seq: i64 = sqlx::query_scalar("SELECT seq FROM chat WHERE id='notice:r'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(seq, 4, "a removed seq is never reused");
    let index: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='chat_session'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(index, 1);
}

#[tokio::test]
async fn prefix_scan_treats_underscore_and_percent_literally() {
    let root = tempfile::tempdir().unwrap();
    let pool = pool::open_pool(&root.path().join("scan.db"), false, false)
        .await
        .unwrap();
    for key in ["memory:a_b:1", "memory:aXb:1", "memory:a%b:1", "memory:a_b"] {
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
            .bind(key)
            .bind(key.as_bytes())
            .execute(&pool)
            .await
            .unwrap();
    }
    let mut connection = pool.acquire().await.unwrap();
    let found = docs::scan(&mut connection, "memory:a_b:").await.unwrap();
    assert_eq!(found, vec![b"memory:a_b:1".to_vec()]);
    let found = docs::scan(&mut connection, "memory:a%").await.unwrap();
    assert_eq!(found, vec![b"memory:a%b:1".to_vec()]);
}

#[test]
fn shipped_storage_settings_keep_encryption_on() {
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../config/storage/storage-settings.json"
    ))
    .unwrap();
    assert!(settings::admin_encryption_enabled(&settings::parse(&bytes).unwrap()).unwrap());
}

#[test]
/// STORAGE-SETTINGS-SAVE: an administrator save accepts the shipped file as it is and refuses
/// an unknown section, an unknown key inside a known section and an invalid value, with the
/// reader's own message; reading the live file stays lenient about unknown keys.
fn administrator_save_accepts_every_key_storage_reads_and_nothing_else() {
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../config/storage/storage-settings.json"
    ))
    .unwrap();
    let shipped = settings::parse(&bytes).unwrap();
    settings::validate(&shipped).unwrap();
    let mut section = shipped.clone();
    section["proxy_trust"] = json!({"enabled": true});
    let error = settings::validate(&section).unwrap_err().to_string();
    assert_eq!(error, "Unknown storage setting proxy_trust");
    assert!(settings::parse(&serde_json::to_vec(&section).unwrap()).is_ok());
    let mut key = shipped.clone();
    key["user_database_pools"]["max_conected"] = json!(64);
    let error = settings::validate(&key).unwrap_err().to_string();
    assert_eq!(
        error,
        "Unknown storage setting user_database_pools.max_conected"
    );
    let mut invalid = shipped.clone();
    invalid["user_database_pools"]["max_connected"] = json!(1);
    assert_eq!(
        settings::validate(&invalid).unwrap_err().to_string(),
        settings::max_connected_users(&invalid)
            .unwrap_err()
            .to_string()
    );
    assert!(settings::validate(&json!({"process": 4})).is_err());
}

#[test]
/// MEMORY-BOUND: the shipped (live) `process.allocator` is valid; a save refuses a value out of range or an unknown key; at start an invalid value is an error the caller logs
/// while keeping glibc's values, and reading the file for everything else is not affected.
fn allocator_setting_is_validated_on_save_and_falls_back_at_start() {
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../config/storage/storage-settings.json"
    ))
    .unwrap();
    let shipped = settings::parse(&bytes).unwrap();
    settings::allocator(&shipped).unwrap();
    assert_eq!(settings::allocator(&json!({})).unwrap(), (0, 0));
    let processors = std::thread::available_parallelism().map_or(1, |n| n.get() as u64);
    let set = |allocator: Value| json!({"process": {"allocator": allocator}});
    assert_eq!(
        settings::allocator(&set(
            json!({"arena_max": 2, "trim_threshold_bytes": 33554432})
        ))
        .unwrap(),
        (2, 33_554_432)
    );
    assert_eq!(
        settings::allocator(&set(json!({"arena_max": 8 * processors}))).unwrap(),
        (8 * processors, 0)
    );
    for bad in [
        json!({"arena_max": 8 * processors + 1}),
        json!({"trim_threshold_bytes": 4096}),
        json!({"trim_threshold_bytes": 2_147_483_648u64}),
        json!({"arena_max": -1}),
        json!({"arenas": 2}),
        json!(4),
    ] {
        let value = set(bad.clone());
        assert!(settings::allocator(&value).is_err(), "{bad}");
        assert!(settings::validate(&value).is_err(), "{bad}");
        // The rest of the file is still read: a bad allocator value never stops a process.
        assert!(
            settings::parse(&serde_json::to_vec(&value).unwrap()).is_ok(),
            "{bad}"
        );
    }
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join(settings::LIVE_SETTINGS);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        &file,
        set(json!({"arena_max": 0, "trim_threshold_bytes": 1})).to_string(),
    )
    .unwrap();
    assert!(settings::start_allocator(&[root.path().to_path_buf()]).is_err());
    let missing = tempfile::tempdir().unwrap();
    assert_eq!(
        settings::start_allocator(&[missing.path().to_path_buf()]).unwrap(),
        (0, 0)
    );
}

#[test]
/// MEMORY-SECRECY R3: the freed-memory wipe ships on (user decision 12-22), absence of it and of
/// glibc's perturb byte is off, and a save refuses a value out of range.
fn wipe_ships_on_and_settings_are_validated() {
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../config/storage/storage-settings.json"
    ))
    .unwrap();
    let shipped = settings::parse(&bytes).unwrap();
    assert!(settings::wipe(&shipped).unwrap().0);
    assert_eq!(settings::wipe(&json!({})).unwrap(), (false, 0));
    let set = |allocator: Value| json!({"process": {"allocator": allocator}});
    assert_eq!(
        settings::wipe(&set(json!({"wipe_on_free": true, "perturb_byte": 255}))).unwrap(),
        (true, 255)
    );
    assert!(settings::validate(&set(json!({"wipe_on_free": true, "perturb_byte": 1}))).is_ok());
    for bad in [
        json!({"perturb_byte": 256}),
        json!({"perturb_byte": -1}),
        json!({"wipe_on_free": 1}),
        json!({"wipe_on_free": "yes"}),
    ] {
        let value = set(bad.clone());
        assert!(settings::wipe(&value).is_err(), "{bad}");
        assert!(settings::validate(&value).is_err(), "{bad}");
        // The glibc values are read on their own.
        assert!(settings::allocator(&value).is_ok(), "{bad}");
    }
}

#[test]
/// The clean-up of long-deleted chats erases only when its switch is there and true: an absent
/// section or key is off, an invalid value is an error the clean-up takes as off, and a save
/// refuses it.
fn deleted_cleanup_is_off_unless_switched_on() {
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../config/storage/storage-settings.json"
    ))
    .unwrap();
    let shipped = settings::parse(&bytes).unwrap();
    settings::validate(&shipped).unwrap();
    settings::deleted_cleanup(&shipped).unwrap();
    for absent in [json!({}), json!({"deleted_sessions": {}})] {
        let cleanup = settings::deleted_cleanup(&absent).unwrap();
        assert!(!cleanup.erase && !cleanup.count && !cleanup.bring_back);
        assert_eq!((cleanup.retention_days, cleanup.copy_days), (30, 14));
        assert_eq!((cleanup.erase_per_day, cleanup.erase_per_pass), (200, 10));
    }
    let off = settings::DeletedCleanup::default();
    assert!(!off.erase && !off.count && !off.bring_back);
    for (key, bad) in [
        ("erase", json!("true")),
        ("erase", json!(1)),
        ("count", json!(null)),
        ("bring_back", json!("no")),
        ("retention_days", json!(0)),
        ("erase_per_day", json!(0)),
        ("erase_per_pass", json!(101)),
        ("copy_days", json!(0)),
        ("eraze", json!(true)),
    ] {
        let value = json!({"deleted_sessions": {key: bad}});
        assert!(settings::validate(&value).is_err(), "{value}");
        if key != "eraze" {
            assert!(settings::deleted_cleanup(&value).is_err(), "{value}");
        }
    }
}

#[test]
/// DICTIONARY-BOUND: the shipped (live) budget is valid, absence means 64 MiB, a save refuses an
/// out-of-range value or an unknown key in the section.
fn dictionary_budget_defaults_to_64_mib_and_is_validated() {
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../config/storage/storage-settings.json"
    ))
    .unwrap();
    let shipped = settings::parse(&bytes).unwrap();
    settings::dictionary_budget(&shipped).unwrap();
    assert_eq!(settings::dictionary_budget(&json!({})).unwrap(), 64 << 20);
    for bad in [json!(1_048_575), json!(1_073_741_825u64), json!("64")] {
        let value = json!({"dictionaries": {"budget_bytes": bad}});
        assert!(settings::dictionary_budget(&value).is_err(), "{value}");
        assert!(settings::validate(&value).is_err(), "{value}");
    }
    assert!(settings::validate(&json!({"dictionaries": {"budget": 1}})).is_err());
}

#[test]
/// MEMORY-BOUND M1b: the shipped (live) automatic release is valid; absence is off; a save refuses an out-of-range value, a non-boolean switch
/// or an unknown key; at start an invalid value is an error the caller logs while the release
/// stays off.
fn auto_release_setting_is_validated() {
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../config/storage/storage-settings.json"
    ))
    .unwrap();
    let shipped = settings::parse(&bytes).unwrap();
    settings::auto_release(&shipped).unwrap();
    settings::validate(&shipped).unwrap();
    assert_eq!(
        settings::auto_release(&json!({})).unwrap(),
        (false, 60, 268_435_456)
    );
    let set = |release: Value| json!({"process": {"allocator": {"auto_release": release}}});
    assert_eq!(
        settings::auto_release(&set(json!({"enabled": true, "interval_seconds": 15,
            "min_free_bytes": 16_777_216u64})))
        .unwrap(),
        (true, 15, 16_777_216)
    );
    assert_eq!(
        settings::auto_release(&set(json!({"enabled": true}))).unwrap(),
        (true, 60, 268_435_456)
    );
    for bad in [
        json!({"enabled": "yes"}),
        json!({"interval_seconds": 14}),
        json!({"interval_seconds": 3601}),
        json!({"min_free_bytes": 1_048_576}),
        json!({"min_free_bytes": 4_294_967_297u64}),
        json!({"every": 60}),
        json!(true),
    ] {
        let value = set(bad.clone());
        assert!(settings::auto_release(&value).is_err(), "{bad}");
        assert!(settings::validate(&value).is_err(), "{bad}");
        assert!(
            settings::parse(&serde_json::to_vec(&value).unwrap()).is_ok(),
            "{bad}"
        );
    }
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join(settings::LIVE_SETTINGS);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, set(json!({"interval_seconds": 1})).to_string()).unwrap();
    assert!(settings::start_auto_release(&[root.path().to_path_buf()]).is_err());
}

#[test]
/// API-TASK-BOUND: the account-pool width, idle lifetime, connect wait and runtime blocking
/// pool are validated in the same file, with the documented defaults when absent.
fn account_pool_and_runtime_bounds_are_validated() {
    let empty = settings::parse(b"{}").unwrap();
    assert_eq!(
        settings::pool_connections(&empty).unwrap(),
        pool::DEFAULT_POOL_CONNECTIONS
    );
    assert_eq!(
        settings::idle_seconds(&empty).unwrap(),
        pool::DEFAULT_IDLE_SECONDS
    );
    assert_eq!(
        settings::connect_wait_ms(&empty).unwrap(),
        pool::DEFAULT_CONNECT_WAIT_MS
    );
    assert_eq!(
        settings::max_blocking_threads(&empty).unwrap(),
        settings::DEFAULT_MAX_BLOCKING_THREADS
    );
    let good = settings::parse(
        br#"{"user_database_pools":{"max_connections":3,"idle_seconds":2,"connect_wait_ms":0},
             "process":{"max_blocking_threads":32}}"#,
    )
    .unwrap();
    assert_eq!(settings::pool_connections(&good).unwrap(), 3);
    assert_eq!(settings::idle_seconds(&good).unwrap(), 2);
    assert_eq!(settings::connect_wait_ms(&good).unwrap(), 0);
    assert_eq!(settings::max_blocking_threads(&good).unwrap(), 32);
    for bad in [
        br#"{"user_database_pools":{"max_connections":0}}"#.as_slice(),
        br#"{"user_database_pools":{"max_connections":9}}"#.as_slice(),
        br#"{"user_database_pools":{"idle_seconds":0}}"#.as_slice(),
        br#"{"user_database_pools":{"idle_seconds":61}}"#.as_slice(),
        br#"{"user_database_pools":{"connect_wait_ms":10001}}"#.as_slice(),
        br#"{"process":{"max_blocking_threads":7}}"#.as_slice(),
        br#"{"process":{"max_blocking_threads":257}}"#.as_slice(),
    ] {
        assert!(
            settings::parse(bad).is_err(),
            "{}",
            String::from_utf8_lossy(bad)
        );
    }
}

#[test]
/// KEPT-COPIES: the kept-copy budget and per-record limit are validated in the storage settings,
/// default to 4 MiB and 1 MiB, and the shipped (live) file is valid.
fn kept_copy_limits_are_validated_and_have_defaults() {
    let empty = settings::parse(b"{}").unwrap();
    assert_eq!(settings::kept_budget(&empty).unwrap(), 4 * 1024 * 1024);
    assert_eq!(settings::kept_record_limit(&empty).unwrap(), 1024 * 1024);
    let shipped = settings::parse(
        &std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../config/storage/storage-settings.json"
        ))
        .unwrap(),
    )
    .unwrap();
    settings::kept_budget(&shipped).unwrap();
    settings::kept_record_limit(&shipped).unwrap();
    let raised = settings::parse(
        br#"{"kept_copies":{"budget_bytes":67108864,"record_limit_bytes":2097152}}"#,
    )
    .unwrap();
    assert_eq!(settings::kept_budget(&raised).unwrap(), 64 * 1024 * 1024);
    assert_eq!(
        settings::kept_record_limit(&raised).unwrap(),
        2 * 1024 * 1024
    );
    // A budget below the default per-record limit lowers the default limit with it.
    let small = settings::parse(br#"{"kept_copies":{"budget_bytes":524288}}"#).unwrap();
    assert_eq!(settings::kept_record_limit(&small).unwrap(), 524288);
    for bad in [
        br#"{"kept_copies":{"budget_bytes":1000}}"#.as_slice(),
        br#"{"kept_copies":{"budget_bytes":67108865}}"#.as_slice(),
        br#"{"kept_copies":{"budget_bytes":"4M"}}"#.as_slice(),
        br#"{"kept_copies":{"record_limit_bytes":1000}}"#.as_slice(),
        br#"{"kept_copies":{"budget_bytes":1048576,"record_limit_bytes":2097152}}"#.as_slice(),
    ] {
        assert!(
            settings::parse(bad).is_err(),
            "{}",
            String::from_utf8_lossy(bad)
        );
    }
}

/// The runtime starts with the live file's blocking-pool size, read before any live-file
/// writer exists; with no live file it keeps the default.
#[test]
fn the_runtime_starts_with_the_live_files_blocking_threads() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join(settings::LIVE_SETTINGS);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, br#"{"process":{"max_blocking_threads":96}}"#).unwrap();
    assert_ne!(96, settings::DEFAULT_MAX_BLOCKING_THREADS);
    assert_eq!(
        settings::start_blocking_threads(&[root.path().to_path_buf()]),
        96
    );
    let empty = tempfile::tempdir().unwrap();
    assert_eq!(
        settings::start_blocking_threads(&[empty.path().to_path_buf()]),
        settings::DEFAULT_MAX_BLOCKING_THREADS
    );
}

#[tokio::test]
/// A slot is taken by a connected plane and given back when the plane is evicted while idle.
/// (Async: dropping a sqlx pool closes it, which needs a Tokio context.)
async fn an_idle_plane_gives_its_connected_slot_back() {
    let free = pool::free_connected_slots();
    let permit = pool::try_connected_slot().expect("a free slot at test start");
    assert_eq!(pool::free_connected_slots(), free - 1);
    let mut states = std::collections::HashMap::new();
    let mut plane =
        pool::UserPlane::new(sqlx::SqlitePool::connect_lazy("sqlite::memory:").unwrap());
    plane.slot = Some(std::sync::Arc::new(permit));
    states.insert("first".to_owned(), plane);
    // A second plane, still held by a Store handle, is kept while the idle one gives way.
    let newer = pool::UserPlane::new(sqlx::SqlitePool::connect_lazy("sqlite::memory:").unwrap());
    let held = newer.clone();
    states.insert("second".to_owned(), newer);
    let removed =
        pool::evict_random_idle(&mut states, &mut rand::thread_rng()).expect("an idle plane");
    assert!(removed.slot.is_some());
    drop(removed);
    assert_eq!(pool::free_connected_slots(), free);
    assert!(states.contains_key("second"));
    drop(held);
}

/// Statement reduction S2 item 8: the tail DELETE runs only when the input got shorter.
#[tokio::test]
async fn a_save_runs_the_tail_delete_only_when_the_input_got_shorter() {
    let root = tempfile::tempdir().unwrap();
    let handle = handle(root.path(), "admin");
    let pool = pool::open_pool(&root.path().join("user_data/admin/admin.db"), true, true)
        .await
        .unwrap();
    let items = |n: usize| {
        (0..n)
            .map(|i| json!({"role":"user","content":format!("item {i}")}))
            .collect::<Vec<_>>()
    };
    // Statements one save of `n` items issues, and the rows stored after it.
    let save = |n: usize| {
        let pool = pool.clone();
        let handle = &handle;
        let run = json!({"id":"r1","status":"running","input":items(n)});
        async move {
            let mut tx = pool.begin().await.unwrap();
            let counter = crate::statement_trace::counter();
            crate::statement_trace::attach(&mut tx, counter)
                .await
                .unwrap();
            let metadata = recovery::save_run_input(&mut tx, handle, "run:r1", &run)
                .await
                .unwrap();
            let statements = counter.load(std::sync::atomic::Ordering::Relaxed);
            docs::upsert(&mut tx, "run:r1", &handle.seal(&metadata).unwrap())
                .await
                .unwrap();
            tx.commit().await.unwrap();
            let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM recovery_input")
                .fetch_one(&pool)
                .await
                .unwrap();
            (statements, rows)
        }
    };
    // First save: metadata read, row read, 3 inserts, no delete.
    assert_eq!(save(3).await, (5, 3));
    // Unchanged: metadata read and row read only.
    assert_eq!(save(3).await, (2, 3));
    // Appended: one insert, still no delete.
    assert_eq!(save(4).await, (3, 4));
    // Shorter: the delete runs and removes the tail.
    assert_eq!(save(1).await, (3, 1));
}

/// Each account's model database has its own key bound to `user:<uid>`: a record sealed for
/// one account opens neither for another account nor with the Model Catalog's key, and its
/// partition document moves that database's `model_catalog` counter.
#[tokio::test]
async fn account_model_databases_have_separate_keys_and_counters() {
    let root = tempfile::tempdir().unwrap();
    let codec = Codec::new(&[5u8; 32]).unwrap();
    let (alice, alice_key) = crate::pool::open_user_models_pool(
        &root.path().join("user_data/alice/models.db"),
        &codec,
        "alice",
    )
    .await
    .unwrap();
    let (_, bob_key) = crate::pool::open_user_models_pool(
        &root.path().join("user_data/bob/models.db"),
        &codec,
        "bob",
    )
    .await
    .unwrap();
    let (_, catalog_key) = crate::pool::open_models_pool(&root.path().join("db/models.db"), &codec)
        .await
        .unwrap();
    let sealed = alice_key.seal(&json!({"api_key":"fixture-only"})).unwrap();
    assert_eq!(
        alice_key.unseal(&sealed).unwrap()["api_key"],
        "fixture-only"
    );
    assert!(bob_key.unseal(&sealed).is_err());
    assert!(catalog_key.unseal(&sealed).is_err());
    let before = crate::revisions::model_catalog(&alice).await.unwrap();
    sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
        .bind(crate::revisions::MODEL_CATALOG_KEY)
        .bind(sealed)
        .execute(&alice)
        .await
        .unwrap();
    assert_eq!(
        crate::revisions::model_catalog(&alice).await.unwrap(),
        before + 1
    );
    // Reopening keeps the same key.
    alice.close().await;
    let (_, again) = crate::pool::open_user_models_pool(
        &root.path().join("user_data/alice/models.db"),
        &codec,
        "alice",
    )
    .await
    .unwrap();
    let probe = again.seal(&json!(1)).unwrap();
    assert!(alice_key.unseal(&probe).is_ok());
}
