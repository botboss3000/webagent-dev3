//! Real encrypted SQLite tests for Models-owned transaction and publication behavior.
use crate::{
    account_catalog::{Adoption, Origin, Source},
    model_selection::Transport,
    platform_catalog::{Entry, Mutation},
    storage::{
        fixtures::{byo_catalog, Fixture},
        RuntimeStorage,
    },
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[tokio::test]
async fn first_catalog_write_is_revision_fenced_and_credentials_remain_separate() {
    let f = Fixture::new().await;
    let repo = f.repo();
    let catalog = byo_catalog();
    let alice = f.storage.user_models("alice").await.unwrap();
    let secret = json!({"api_key":concat!("synthetic-","private-key")});
    alice
        .put("provider_credential:synthetic", &secret)
        .await
        .unwrap();
    let (one, two) = tokio::join!(
        repo.save_model_catalog(&catalog, 0),
        repo.save_model_catalog(&catalog, 0)
    );
    assert_eq!(one.is_ok() as u8 + two.is_ok() as u8, 1);
    let saved = repo.model_catalog_of("alice").await.unwrap();
    assert_eq!(saved.revision, 1);
    assert!(!serde_json::to_string(&saved)
        .unwrap()
        .contains("synthetic-private-key"));
    // The partition lives in alice's own model database, sealed with her key, not in the
    // application or Model Catalog database.
    let encrypted: Vec<u8> =
        sqlx::query_scalar("SELECT value FROM docs WHERE key='model_selection:catalog:v1'")
            .fetch_one(&alice.pool)
            .await
            .unwrap();
    assert!(serde_json::from_slice::<Value>(&encrypted).is_err());
    let shared: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT value FROM docs WHERE key='model_selection:catalog:v1'")
            .fetch_optional(&f.storage.app)
            .await
            .unwrap();
    assert!(shared.is_none());
    assert_eq!(
        alice
            .get("provider_credential:synthetic")
            .await
            .unwrap()
            .unwrap(),
        secret
    );
    // Another owner's record is refused in alice's partition.
    let mut forged = saved.clone();
    forged.connections.get_mut("connection").unwrap().owner_id = "admin".into();
    assert!(repo
        .save_model_catalog(&forged, saved.revision)
        .await
        .is_err());
    assert_eq!(repo.model_catalog_of("alice").await.unwrap(), saved);
    // Admin's partition is separate and empty.
    assert!(repo
        .model_catalog_of("admin")
        .await
        .unwrap()
        .entries
        .is_empty());
}

/// A record sealed with one account's model key opens neither with another account's.
#[tokio::test]
async fn one_accounts_model_record_does_not_open_for_another() {
    let f = Fixture::new().await;
    let alice = f.storage.user_models("alice").await.unwrap();
    let admin = f.storage.user_models("admin").await.unwrap();
    let sealed = alice.seal(&json!({"api_key":"fixture-only"})).unwrap();
    assert_eq!(alice.unseal(&sealed).unwrap()["api_key"], "fixture-only");
    assert!(admin.unseal(&sealed).is_err());
    assert!(f.storage.models_unseal(&sealed).is_err());
}

/// An agent's roster may name only its owner's models: alice's model on admin's agent, or
/// admin's roster in alice's partition, is refused.
#[tokio::test]
async fn a_roster_naming_another_owners_model_is_refused() {
    use crate::model_selection::{AgentModels, ModelRole, RoleAssignment};
    let f = Fixture::new().await;
    let repo = f.repo();
    let mut catalog = byo_catalog();
    // Alice grants her model to admin's agent: refused, it is not her agent.
    catalog
        .connections
        .get_mut("connection")
        .unwrap()
        .allowed_agents
        .insert("shared_default".into());
    catalog
        .entries
        .get_mut("model")
        .unwrap()
        .allowed_agents
        .insert("shared_default".into());
    assert!(repo.save_model_catalog(&catalog, 0).await.is_err());
    // A roster for admin's agent in alice's partition is refused too.
    let mut catalog = byo_catalog();
    catalog.agent_models.insert(
        "shared_default".into(),
        AgentModels {
            retired_limits: Default::default(),
            efforts: BTreeMap::new(),
            agent_id: "shared_default".into(),
            owner_id: "admin".into(),
            entry_ids: vec!["model".into()],
            roles: BTreeMap::from([(ModelRole::Standard, RoleAssignment::new("model"))]),
            mode_models: Default::default(),
            aliases: BTreeMap::new(),
            compaction: BTreeMap::new(),
            revision: 1,
        },
    );
    assert!(repo.save_model_catalog(&catalog, 0).await.is_err());
    // Admin's partition cannot carry alice's model either.
    let mut forged = byo_catalog();
    forged.owner_id = "admin".into();
    assert!(repo.save_model_catalog(&forged, 0).await.is_err());
    assert!(repo
        .agent_model_catalog("shared_default")
        .await
        .unwrap()
        .agent_models
        .is_empty());
}

#[tokio::test]
async fn adoption_rolls_back_every_record_and_replay_cannot_change_the_request() {
    let f = Fixture::new().await;
    f.add_agent("alice-agent", "alice").await;
    let repo = f.repo();
    let saved = repo.save_model_catalog(&byo_catalog(), 0).await.unwrap();
    let input = Adoption {
        client_request_id: "adopt-once".into(),
        expected_roster_revision: 0,
        source: Source {
            origin: Origin::Byo,
            entry_id: "byo:model".into(),
        },
        alias: "Chosen".into(),
    };
    // Only the agent's owner adds models: alice manages admin's agent but does not own it.
    assert!(repo
        .adopt_byo_source("alice", "shared_default", &input)
        .await
        .is_err());
    let alice = f.storage.user_models("alice").await.unwrap();
    let original_rows: Vec<(String, Vec<u8>)> =
        sqlx::query_as("SELECT key,value FROM docs ORDER BY key")
            .fetch_all(&alice.pool)
            .await
            .unwrap();
    sqlx::raw_sql("CREATE TRIGGER reject_adoption_receipt BEFORE INSERT ON events WHEN NEW.kind='model_adopted' BEGIN SELECT RAISE(ABORT,'test late event failure'); END;").execute(&f.storage.app).await.unwrap();
    assert!(repo
        .adopt_byo_source("alice", "alice-agent", &input)
        .await
        .is_err());
    assert_eq!(repo.model_catalog_of("alice").await.unwrap(), saved);
    let restored_rows: Vec<(String, Vec<u8>)> =
        sqlx::query_as("SELECT key,value FROM docs ORDER BY key")
            .fetch_all(&alice.pool)
            .await
            .unwrap();
    assert_eq!(restored_rows, original_rows);
    let extras:i64=sqlx::query_scalar("SELECT COUNT(*) FROM docs WHERE key LIKE 'receipt:model-adoption:%' OR key LIKE 'model_adoption:v1:%'").fetch_one(&alice.pool).await.unwrap();
    assert_eq!(extras, 0);
    sqlx::query("DROP TRIGGER reject_adoption_receipt")
        .execute(&f.storage.app)
        .await
        .unwrap();
    let accepted = repo
        .adopt_byo_source("alice", "alice-agent", &input)
        .await
        .unwrap();
    let stable = repo.model_catalog_of("alice").await.unwrap();
    assert_eq!(accepted["roster_revision"], 1);
    assert!(stable.agent_models["alice-agent"].roles.is_empty());
    assert_eq!(
        repo.adopt_byo_source("alice", "alice-agent", &input)
            .await
            .unwrap(),
        accepted
    );
    assert_eq!(repo.model_catalog_of("alice").await.unwrap(), stable);
    let mut reused = input.clone();
    reused.alias = "Different".into();
    assert!(repo
        .adopt_byo_source("alice", "alice-agent", &reused)
        .await
        .is_err());
    assert_eq!(repo.model_catalog_of("alice").await.unwrap(), stable);
    // Deleting the model unassigns it from every one of alice's agents.
    repo.delete_byo_entry("alice", "byo:model").await.unwrap();
    let after = repo.agent_model_catalog("alice-agent").await.unwrap();
    assert!(after.agent_models["alice-agent"].entry_ids.is_empty());
    assert!(!after.entries.contains_key("model"));
}

#[tokio::test]
async fn platform_rotation_and_rollback_never_restore_a_cleared_secret() {
    let f = Fixture::new().await;
    let repo = f.repo();
    let entry = Entry {
        id: "model".into(),
        display_name: "Published".into(),
        upstream_model: "model-a".into(),
        transport: Transport::DEEPSEEK,
        capabilities: BTreeSet::from(["text".into()]),
        bridge_client: None,
        bridge_route: None,
        compaction: Default::default(),
        effort: None,
        backups: Vec::new(),
        auto_resume_on_usage_reset: false,
        administrators_only: false,
    };
    repo.mutate_platform_roster(
        0,
        Mutation::Draft {
            entries: BTreeMap::from([("model".into(), entry.clone())]),
        },
        "admin",
    )
    .await
    .unwrap();
    let first = repo
        .platform_credential_set("model", 1, Some("synthetic-key-one"), "admin")
        .await
        .unwrap();
    repo.mutate_platform_roster(2, Mutation::Publish { rollback: None }, "admin")
        .await
        .unwrap();
    assert_eq!(
        repo.platform_tokens_pinned(&entry, &first).await.unwrap()["api_key"],
        "synthetic-key-one"
    );
    let second = repo
        .platform_credential_set("model", 3, Some("synthetic-key-two"), "admin")
        .await
        .unwrap();
    assert_ne!(first, second);
    // A published entry's new key waits for Publish: the current key keeps serving.
    assert_eq!(
        repo.platform_tokens_pinned(&entry, &first).await.unwrap()["api_key"],
        "synthetic-key-one"
    );
    assert!(repo.platform_tokens_pinned(&entry, &second).await.is_err());
    assert_eq!(repo.platform_pending_keys().await.unwrap(), ["model"]);
    repo.mutate_platform_roster(4, Mutation::Publish { rollback: None }, "admin")
        .await
        .unwrap();
    assert!(repo.platform_pending_keys().await.unwrap().is_empty());
    // Promoted: the new pin serves, and the pin taken before Publish keeps working.
    for pin in [&first, &second] {
        assert_eq!(
            repo.platform_tokens_pinned(&entry, pin).await.unwrap()["api_key"],
            "synthetic-key-two"
        );
    }
    assert_eq!(
        repo.platform_credential_generation(&entry).await.unwrap(),
        second
    );
    // Clearing is immediate and retires every pin.
    repo.platform_credential_set("model", 5, None, "admin")
        .await
        .unwrap();
    assert!(repo.platform_tokens_pinned(&entry, &first).await.is_err());
    repo.mutate_platform_roster(6, Mutation::Publish { rollback: Some(3) }, "admin")
        .await
        .unwrap();
    assert!(!repo.platform_credential_configured(&entry).await.unwrap());
    assert!(repo.platform_tokens_pinned(&entry, &second).await.is_err());
    let roster = repo.platform_roster().await.unwrap().unwrap();
    assert!(!serde_json::to_string(&roster)
        .unwrap()
        .contains("synthetic-key"));
}

#[tokio::test]
async fn live_model_source_and_dispatch_recheck_access_and_credential_generation() {
    let f = Fixture::new().await;
    let repo = f.repo();
    let entry = Entry {
        id: "model".into(),
        display_name: "Published".into(),
        upstream_model: "model-a".into(),
        transport: Transport::DEEPSEEK,
        capabilities: BTreeSet::from(["text".into()]),
        bridge_client: None,
        bridge_route: None,
        compaction: Default::default(),
        effort: None,
        backups: Vec::new(),
        auto_resume_on_usage_reset: false,
        administrators_only: false,
    };
    repo.mutate_platform_roster(
        0,
        Mutation::Draft {
            entries: BTreeMap::from([("model".into(), entry.clone())]),
        },
        "admin",
    )
    .await
    .unwrap();
    repo.platform_credential_set("model", 1, Some("synthetic-key-one"), "admin")
        .await
        .unwrap();
    repo.mutate_platform_roster(2, Mutation::Publish { rollback: None }, "admin")
        .await
        .unwrap();
    let access = repo.access();
    let source = Source {
        origin: Origin::Platform,
        entry_id: "platform:model".into(),
    };
    let pin = repo.pin_platform_source("alice", &source).await.unwrap();
    assert_eq!(
        repo.platform_dispatch_tokens("alice", "shared_default", &pin)
            .await
            .unwrap()["api_key"],
        "synthetic-key-one"
    );
    repo.platform_credential_set("model", 3, Some("synthetic-key-two"), "admin")
        .await
        .unwrap();
    // Waiting for Publish: the pinned key still serves.
    assert_eq!(
        repo.platform_dispatch_tokens("alice", "shared_default", &pin)
            .await
            .unwrap()["api_key"],
        "synthetic-key-one"
    );
    repo.mutate_platform_roster(4, Mutation::Publish { rollback: None }, "admin")
        .await
        .unwrap();
    assert_eq!(
        repo.platform_dispatch_tokens("alice", "shared_default", &pin)
            .await
            .unwrap()["api_key"],
        "synthetic-key-two"
    );
    let fresh = repo.pin_platform_source("alice", &source).await.unwrap();
    assert!(repo
        .platform_dispatch_tokens("alice", "shared_default", &fresh)
        .await
        .is_ok());
    access
        .assign_agent_membership(
            "admin",
            "alice",
            "shared_default",
            webagent_access::Relationship::Revoked,
            false,
            1,
        )
        .await
        .unwrap();
    assert!(repo
        .platform_dispatch_tokens("alice", "shared_default", &fresh)
        .await
        .is_err());
    // With access read through the chat instead (a hidden Designer chat lifts its owner) the
    // key serves only while that access admits.
    let mut through_chat = repo.live_access("alice", "shared_default").await.unwrap();
    assert!(repo
        .platform_tokens_with_access("alice", &fresh, &through_chat)
        .await
        .is_err());
    through_chat.relationship = webagent_access::Relationship::Caller;
    assert!(through_chat.admitted());
    assert_eq!(
        repo.platform_tokens_with_access("alice", &fresh, &through_chat)
            .await
            .unwrap()["api_key"],
        "synthetic-key-two"
    );
}

/// A key waiting for Publish is dropped by the clear route's call and by a rollback; the
/// published key keeps serving throughout.
#[tokio::test]
async fn platform_pending_keys_clear_without_touching_the_live_key() {
    let f = Fixture::new().await;
    let repo = f.repo();
    let entry = Entry {
        id: "model".into(),
        display_name: "Published".into(),
        upstream_model: "model-a".into(),
        transport: Transport::DEEPSEEK,
        capabilities: BTreeSet::from(["text".into()]),
        bridge_client: None,
        bridge_route: None,
        compaction: Default::default(),
        effort: None,
        backups: Vec::new(),
        auto_resume_on_usage_reset: false,
        administrators_only: false,
    };
    repo.mutate_platform_roster(
        0,
        Mutation::Draft {
            entries: BTreeMap::from([("model".into(), entry.clone())]),
        },
        "admin",
    )
    .await
    .unwrap();
    let live = repo
        .platform_credential_set("model", 1, Some("synthetic-key-one"), "admin")
        .await
        .unwrap();
    repo.mutate_platform_roster(2, Mutation::Publish { rollback: None }, "admin")
        .await
        .unwrap();
    repo.platform_credential_set("model", 3, Some("synthetic-key-two"), "admin")
        .await
        .unwrap();
    assert_eq!(repo.platform_pending_keys().await.unwrap(), ["model"]);
    assert!(repo
        .platform_pending_clear("model", 4, "admin")
        .await
        .unwrap());
    assert!(repo.platform_pending_keys().await.unwrap().is_empty());
    assert!(!repo
        .platform_pending_clear("model", 5, "admin")
        .await
        .unwrap());
    assert_eq!(
        repo.platform_tokens_pinned(&entry, &live).await.unwrap()["api_key"],
        "synthetic-key-one"
    );
    repo.platform_credential_set("model", 5, Some("synthetic-key-three"), "admin")
        .await
        .unwrap();
    repo.mutate_platform_roster(6, Mutation::Publish { rollback: Some(3) }, "admin")
        .await
        .unwrap();
    assert!(repo.platform_pending_keys().await.unwrap().is_empty());
    assert!(repo.platform_credential_configured(&entry).await.unwrap());
    assert_eq!(
        repo.platform_tokens_pinned(&entry, &live).await.unwrap()["api_key"],
        "synthetic-key-one"
    );
    let roster = repo.platform_roster().await.unwrap().unwrap();
    assert!(!serde_json::to_string(&roster)
        .unwrap()
        .contains("synthetic-key"));
    // A waiting key never follows its entry to another provider.
    repo.platform_credential_set(
        "model",
        roster.revision,
        Some("synthetic-key-four"),
        "admin",
    )
    .await
    .unwrap();
    assert_eq!(repo.platform_pending_keys().await.unwrap(), ["model"]);
    let mut moved = entry.clone();
    moved.transport = Transport::OPENROUTER;
    let revision = repo.platform_roster().await.unwrap().unwrap().revision;
    repo.mutate_platform_roster(
        revision,
        Mutation::Draft {
            entries: BTreeMap::from([("model".into(), moved.clone())]),
        },
        "admin",
    )
    .await
    .unwrap();
    assert!(repo.platform_pending_keys().await.unwrap().is_empty());
    let revision = repo.platform_roster().await.unwrap().unwrap().revision;
    repo.mutate_platform_roster(revision, Mutation::Publish { rollback: None }, "admin")
        .await
        .unwrap();
    assert!(!repo.platform_credential_configured(&moved).await.unwrap());
}
