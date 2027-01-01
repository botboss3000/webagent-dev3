//! Saving the live policy while the server's run limit is below a level's (#661). One test in a
//! process of its own: it installs the process-wide live-file writer and sets the checkout.
use anyhow::Result;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use webagent_access::policy_file::LIVE_POLICY;
use webagent_access::storage::{RecordCodec, Repository};

/// Records as plain JSON.
struct Plain;
impl RecordCodec for Plain {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(value)?)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        Ok(serde_json::from_slice(value)?)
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

fn read(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// A file of this repository copied into `checkout` with `change` made to it.
fn copied(checkout: &Path, file: &str, change: impl Fn(&mut Value)) -> PathBuf {
    let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut value = read(&shipped.join(file));
    change(&mut value);
    let path = checkout.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    path
}

#[tokio::test]
async fn a_policy_save_keeps_the_level_limits_it_did_not_change() {
    let checkout = tempfile::tempdir().unwrap();
    let runtime = tempfile::tempdir().unwrap();
    std::env::set_var("V3_CHECKOUT_ROOT", checkout.path());
    std::env::set_var("V3_RUNTIME_ROOT", runtime.path());
    // As in the containers, the working directory is not the checkout.
    std::env::set_current_dir(runtime.path()).unwrap();
    let root = checkout.path().to_owned();
    webagent_configuration::live::install_writer(move |file, body, expected| {
        let path = root.join(file);
        assert_eq!(std::fs::read(&path)?, expected);
        Ok(std::fs::write(
            path,
            body.expect("a policy is never deleted"),
        )?)
    });
    let policy = copied(checkout.path(), LIVE_POLICY, |policy| {
        policy["tiers"]["plus"]["max_active_runs"] = json!(9);
        policy["registration"] = json!("open");
    });
    copied(
        checkout.path(),
        "config/engine/loop-runtime.json",
        |runtime| runtime["scheduler"]["max_active_runs"] = json!(4),
    );
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    let state = tempfile::tempdir().unwrap();
    let repo = Repository::new(
        state.path(),
        &pool,
        &pool,
        &pool,
        "shared_default",
        "admin",
        &Plain,
    );
    let plus = |policy: &Value| policy["tiers"]["plus"]["max_active_runs"].clone();
    assert_eq!(plus(&repo.read_access_policy().unwrap()), 4, "in use");

    repo.set_registration_policy("restricted").unwrap();
    let saved = read(&policy);
    assert_eq!(saved["registration"], "restricted");
    assert_eq!(plus(&saved), 9, "a registration save");
    assert_eq!(plus(&repo.read_access_policy().unwrap()), 4, "in use");

    let revision = saved["revision"].as_u64().unwrap();
    repo.save_page_policy(json!({}), revision).unwrap();
    let saved = read(&policy);
    assert_eq!(saved["revision"], revision + 1);
    assert_eq!(plus(&saved), 9, "a page policy save");

    // The level's own save writes what it was given, also the server's limit itself. All its
    // accounts can be read; the database has no table for the record of the change, so the step
    // after the file fails.
    sqlx::raw_sql("CREATE TABLE user_accounts(user_id TEXT PRIMARY KEY,value BLOB NOT NULL)")
        .execute(&pool)
        .await
        .unwrap();
    let tiers = repo.entitlement_tiers().await.unwrap();
    let level = tiers.into_iter().find(|tier| tier.id == "plus").unwrap();
    let revision = level.revision;
    repo.save_entitlement_tier(level, revision)
        .await
        .unwrap_err();
    assert_eq!(plus(&read(&policy)), 4, "the level's own save");
}
