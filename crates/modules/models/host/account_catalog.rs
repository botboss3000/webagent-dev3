//! Root composition delegates Models domain and persistence to its independently compiled package.
use crate::agent_storage::AgentStorageStoreExt;
use crate::model_selection::ModelSelectionStoreExt;
use crate::platform_catalog::PlatformModelsStoreExt;
use crate::store::Store;
use crate::store::StoreRootExt;
use anyhow::Result;
#[cfg(test)]
use serde_json::json;
use serde_json::Value;
#[cfg(test)]
use std::collections::{BTreeMap, BTreeSet};
#[cfg(test)]
use webagent_access_host_storage::AccessRepositoryStore;
#[cfg(test)]
use webagent_accounts_host::AccountsStore;
pub use webagent_models::account_catalog::*;
/// Store methods of this file as a root-local extension trait (root split S1): the root's
/// `Store` can become a plain alias of the storage handle once no inherent impl remains.
pub(crate) trait AccountModelsStoreExt {
    #[cfg(test)]
    async fn save_account_model_preferences(
        &self,
        user: &str,
        input: &Preferences,
    ) -> Result<Preferences>;
    #[cfg(test)]
    async fn account_model_choices(&self, user: &str) -> Result<Value>;
    #[cfg(test)]
    async fn account_model_preferences(&self, user: &str) -> Result<Preferences>;
    #[cfg(test)]
    async fn resolve_account_model_source(
        &self,
        user: &str,
        source: &Source,
    ) -> Result<ResolvedSource>;
    #[cfg(test)]
    async fn delete_byo_entry(&self, user: &str, source_id: &str) -> Result<Value>;
    #[cfg(test)]
    async fn adopt_byo_source(&self, user: &str, agent: &str, input: &Adoption) -> Result<Value>;
    async fn seed_new_agent_default(&self, user: &str, agent: &str) -> Result<bool>;
    #[cfg(test)]
    async fn agent_model_adoptions(&self, user: &str, agent: &str) -> Result<Value>;
    #[cfg(test)]
    async fn pin_platform_source(&self, user: &str, source: &Source) -> Result<PlatformPin>;
    async fn platform_dispatch_tokens(
        &self,
        user: &str,
        agent: &str,
        pin: &PlatformPin,
    ) -> Result<Value>;
}
impl AccountModelsStoreExt for Store {
    #[cfg(test)]
    async fn save_account_model_preferences(
        &self,
        user: &str,
        input: &Preferences,
    ) -> Result<Preferences> {
        self.models_repository()
            .save_account_model_preferences(user, input)
            .await
    }
    #[cfg(test)]
    async fn account_model_choices(&self, user: &str) -> Result<Value> {
        self.models_repository().account_model_choices(user).await
    }
    #[cfg(test)]
    async fn account_model_preferences(&self, user: &str) -> Result<Preferences> {
        self.models_repository()
            .account_model_preferences(user)
            .await
    }
    #[cfg(test)]
    async fn resolve_account_model_source(
        &self,
        user: &str,
        source: &Source,
    ) -> Result<ResolvedSource> {
        self.models_repository()
            .resolve_account_model_source(user, source)
            .await
    }
    #[cfg(test)]
    async fn delete_byo_entry(&self, user: &str, source_id: &str) -> Result<Value> {
        self.models_repository()
            .delete_byo_entry(user, source_id)
            .await
    }
    #[cfg(test)]
    async fn adopt_byo_source(&self, user: &str, agent: &str, input: &Adoption) -> Result<Value> {
        self.for_agent(agent)
            .await?
            .models_repository()
            .adopt_byo_source(user, agent, input)
            .await
    }
    async fn seed_new_agent_default(&self, user: &str, agent: &str) -> Result<bool> {
        self.for_agent(agent)
            .await?
            .models_repository()
            .seed_new_agent_default(user, agent)
            .await
    }
    #[cfg(test)]
    async fn agent_model_adoptions(&self, user: &str, agent: &str) -> Result<Value> {
        self.for_agent(agent)
            .await?
            .models_repository()
            .agent_model_adoptions(user, agent)
            .await
    }

    #[cfg(test)]
    async fn pin_platform_source(&self, user: &str, source: &Source) -> Result<PlatformPin> {
        self.models_repository()
            .pin_platform_source(user, source)
            .await
    }
    async fn platform_dispatch_tokens(
        &self,
        user: &str,
        agent: &str,
        pin: &PlatformPin,
    ) -> Result<Value> {
        self.for_agent(agent)
            .await?
            .models_repository()
            .platform_dispatch_tokens(user, agent, pin)
            .await
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::account_catalog::AccountModelsStoreExt;
    use crate::model_selection::ModelSelectionStoreExt;
    #[tokio::test]
    async fn unsaved_catalog_exposes_nothing_and_forged_preferences_fail() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let choices = app.store.account_model_choices("admin").await.unwrap();
        assert_eq!(choices["available_platform_models"], json!([]));
        let mut preferences = Preferences::default();
        preferences
            .selected_platform_ids
            .insert("platform:forged".into());
        assert!(app
            .store
            .save_account_model_preferences("admin", &preferences)
            .await
            .is_err());
        assert!(app.store.account_model_choices("unknown").await.is_err());
        let saved = app
            .store
            .save_account_model_preferences("admin", &Preferences::default())
            .await
            .unwrap();
        assert_eq!(saved.revision, 1);
        assert!(app
            .store
            .save_account_model_preferences("admin", &Preferences::default())
            .await
            .is_err());
        let text = choices.to_string();
        assert!(!text.contains("credential_ref"));
        assert!(!text.contains("fixture-only"));
    }
    #[tokio::test]
    async fn deleting_a_saved_model_unassigns_it_from_every_agent() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let catalog = app.store.model_catalog_of("admin").await.unwrap();
        let owned = catalog
            .entries
            .values()
            .find(|e| e.owner_id == "admin")
            .unwrap()
            .id
            .clone();
        let source = byo_id(&owned);
        assert!(app
            .store
            .delete_byo_entry("unknown", &source)
            .await
            .is_err());
        assert!(app.store.delete_byo_entry("admin", &owned).await.is_err());
        app.store.delete_byo_entry("admin", &source).await.unwrap();
        let catalog = app.store.model_catalog_of("admin").await.unwrap();
        assert!(!catalog.entries.contains_key(&owned));
        for roster in catalog.agent_models.values() {
            assert!(!roster.entry_ids.contains(&owned));
            assert!(roster.roles.values().all(|r| r.entry_id != owned));
            assert!(roster
                .aliases
                .iter()
                .all(|(id, aliases)| id != &owned && !aliases.contains(&owned)));
        }
        let choices = app.store.account_model_choices("admin").await.unwrap();
        assert!(!choices.to_string().contains(&source));
        assert!(app.store.delete_byo_entry("admin", &source).await.is_err());
    }
}
#[cfg(test)]
mod source_tests {
    use super::*;
    use crate::account_catalog::AccountModelsStoreExt;
    use crate::model_selection::ModelSelectionStoreExt;
    use crate::platform_catalog::PlatformModelsStoreExt;
    #[tokio::test]
    async fn sources_rehydrate_live_identity_and_never_trust_client_transport() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let catalog = app.store.model_catalog_of("admin").await.unwrap();
        let owned = catalog
            .entries
            .values()
            .find(|e| e.owner_id == "admin")
            .unwrap();
        let source = Source {
            origin: Origin::Byo,
            entry_id: byo_id(&owned.id),
        };
        match app
            .store
            .resolve_account_model_source("admin", &source)
            .await
            .unwrap()
        {
            ResolvedSource::Byo { entry, connection } => {
                assert_eq!(entry.id, owned.id);
                assert_eq!(connection.id, owned.connection_id);
            }
            _ => panic!("BYO source changed origin"),
        }
        assert!(app
            .store
            .resolve_account_model_source("unknown", &source)
            .await
            .is_err());
        assert!(app
            .store
            .resolve_account_model_source(
                "admin",
                &Source {
                    origin: Origin::Platform,
                    entry_id: source.entry_id
                }
            )
            .await
            .is_err());
        assert!(serde_json::from_value::<Source>(
            json!({"origin":"byo","entry_id":"byo:owned","transport":"deepseek"})
        )
        .is_err());
        assert!(serde_json::from_value::<Source>(
            json!({"origin":"byo","entry_id":"byo:owned","credential_ref":"forged"})
        )
        .is_err());
    }
    #[tokio::test]
    async fn platform_resolution_requires_publication_and_rechecks_removal() {
        use crate::platform_catalog::{Entry, Mutation};
        let (_root, app) = crate::runtime_tests::fixture().await;
        let user = app
            .store
            .create_user_account("resolver_user", "fixture-only-password-hash")
            .await
            .unwrap();
        let user = user["user_id"].as_str().unwrap();
        app.store
            .update_account_access(user, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        let entry = Entry {
            id: "model".into(),
            display_name: "Published".into(),
            upstream_model: "deepseek-chat".into(),
            transport: crate::model_selection::Transport::DEEPSEEK,
            capabilities: BTreeSet::from(["text".into()]),
            bridge_client: None,
            bridge_route: None,
            compaction: Default::default(),
            effort: None,
            backups: Vec::new(),
            auto_resume_on_usage_reset: false,
            administrators_only: false,
        };
        app.store
            .mutate_platform_roster(
                0,
                Mutation::Draft {
                    entries: BTreeMap::from([("model".into(), entry)]),
                },
                "admin",
            )
            .await
            .unwrap();
        let source = Source {
            origin: Origin::Platform,
            entry_id: platform_id("model"),
        };
        assert!(app
            .store
            .resolve_account_model_source(user, &source)
            .await
            .is_err());
        app.store
            .mutate_platform_roster(1, Mutation::Publish { rollback: None }, "admin")
            .await
            .unwrap();
        match app
            .store
            .resolve_account_model_source(user, &source)
            .await
            .unwrap()
        {
            ResolvedSource::Platform {
                publication_revision,
                entry,
            } => {
                assert_eq!(publication_revision, 2);
                assert_eq!(entry.display_name, "Published");
            }
            _ => panic!("Platform source changed origin"),
        }
        // Removing a model from the published catalog withdraws it from every account.
        app.store
            .mutate_platform_roster(
                2,
                Mutation::Draft {
                    entries: BTreeMap::new(),
                },
                "admin",
            )
            .await
            .unwrap();
        app.store
            .mutate_platform_roster(3, Mutation::Publish { rollback: None }, "admin")
            .await
            .unwrap();
        assert!(app
            .store
            .resolve_account_model_source(user, &source)
            .await
            .is_err());
    }
}
#[cfg(test)]
mod adoption_tests {
    use super::*;
    use crate::account_catalog::AccountModelsStoreExt;
    use crate::agent_storage::AgentStorageStoreExt;
    use crate::model_selection::ModelSelectionStoreExt;
    #[tokio::test]
    async fn byo_adoption_is_atomic_fenced_and_role_free() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let pool = crate::agent_storage::open_agent_pool(&app.store.root, "adoption_agent")
            .await
            .unwrap();
        sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES('adoption_agent','Adoption','','openai_subscription','','active',?,1,0,0)")
            .bind(app.store.seal(&json!({"owner_id":"admin"})).unwrap()).execute(&pool).await.unwrap();
        pool.close().await;
        app.store
            .register_agent("adoption_agent", "admin")
            .await
            .unwrap();
        let catalog = app.store.model_catalog_of("admin").await.unwrap();
        let entry = catalog
            .entries
            .values()
            .find(|entry| entry.owner_id == "admin")
            .unwrap();
        let input = Adoption {
            client_request_id: "adopt_once".into(),
            expected_roster_revision: 0,
            source: Source {
                origin: Origin::Byo,
                entry_id: byo_id(&entry.id),
            },
            alias: "Local alias".into(),
        };
        let saved = app
            .store
            .adopt_byo_source("admin", "adoption_agent", &input)
            .await
            .unwrap();
        let catalog = app.store.model_catalog_of("admin").await.unwrap();
        assert!(catalog.agent_models["adoption_agent"].roles.is_empty());
        assert_eq!(
            catalog.agent_models["adoption_agent"].entry_ids,
            vec![entry.id.clone()]
        );
        assert_eq!(catalog.entries[&entry.id].display_name, entry.display_name);
        let readback = app
            .store
            .agent_model_adoptions("admin", "adoption_agent")
            .await
            .unwrap();
        assert_eq!(readback[&entry.id]["alias"], "Local alias");
        assert!(!readback.to_string().contains("credential_ref"));
        assert!(!readback.to_string().contains("adopted_by"));
        assert!(app
            .store
            .agent_model_adoptions("unknown", "adoption_agent")
            .await
            .is_err());
        assert_eq!(
            app.store
                .adopt_byo_source("admin", "adoption_agent", &input)
                .await
                .unwrap(),
            saved
        );
        assert_eq!(app.store.model_catalog_of("admin").await.unwrap(), catalog);
        let mut changed = input.clone();
        changed.alias = "Different".into();
        assert!(app
            .store
            .adopt_byo_source("admin", "adoption_agent", &changed)
            .await
            .is_err());
        changed.client_request_id = "new_request".into();
        assert!(app
            .store
            .adopt_byo_source("admin", "adoption_agent", &changed)
            .await
            .is_err());
        assert!(app
            .store
            .adopt_byo_source("unknown", "adoption_agent", &input)
            .await
            .is_err());
        assert!(serde_json::from_value::<Adoption>(
            json!({"client_request_id":"x","expected_roster_revision":0,
            "source":{"origin":"byo","entry_id":"byo:x"},"alias":"x","credential_ref":"forged"})
        )
        .is_err());
    }
}
#[cfg(test)]
mod platform_pin_tests {
    use super::*;
    use crate::account_catalog::AccountModelsStoreExt;
    use crate::platform_catalog::PlatformModelsStoreExt;
    /// Somebody of a client group uses a catalog model on an agent of that group, and only there.
    #[tokio::test]
    async fn a_client_person_uses_a_catalog_model_on_their_groups_agent() {
        use crate::platform_catalog::{Entry, Mutation};
        use webagent_accounts_host::{groups, place};
        let (_root, app) = crate::runtime_tests::fixture().await;
        let store = &app.store;
        // Guests are let in only then.
        store
            .access_repository()
            .set_registration_policy("open")
            .unwrap();
        let (a, b) = (
            place::make_group(&store.root, &store.app_pool, &store.codec, "client-a")
                .await
                .unwrap(),
            place::make_group(&store.root, &store.app_pool, &store.codec, "client-b")
                .await
                .unwrap(),
        );
        let guest = groups::open(store, a.clone())
            .await
            .unwrap()
            .repository()
            .create_guest_account(crate::access::initial_guest_access())
            .await
            .unwrap();
        let guest = guest["user_id"].as_str().unwrap();
        let entry = Entry {
            id: "model".into(),
            display_name: "Pinned".into(),
            upstream_model: "deepseek-chat".into(),
            transport: crate::model_selection::Transport::DEEPSEEK,
            capabilities: BTreeSet::from(["text".into()]),
            bridge_client: None,
            bridge_route: None,
            compaction: Default::default(),
            effort: None,
            backups: Vec::new(),
            auto_resume_on_usage_reset: false,
            administrators_only: false,
        };
        let draft = Mutation::Draft {
            entries: BTreeMap::from([("model".into(), entry)]),
        };
        store
            .mutate_platform_roster(0, draft, "admin")
            .await
            .unwrap();
        store
            .platform_credential_set("model", 1, Some("fixture-first-key"), "admin")
            .await
            .unwrap();
        store
            .mutate_platform_roster(2, Mutation::Publish { rollback: None }, "admin")
            .await
            .unwrap();
        let source = Source {
            origin: Origin::Platform,
            entry_id: platform_id("model"),
        };
        let pin = store.pin_platform_source(guest, &source).await.unwrap();
        let agent = store.for_agent("shared_default").await.unwrap();
        for (accounts, allowed) in [
            (a.as_str(), true),
            (b.as_str(), false),
            ("app_accounts", false),
        ] {
            sqlx::query("UPDATE agents SET accounts_id=?,revision=revision+1")
                .bind(accounts)
                .execute(&agent.agent_pool)
                .await
                .unwrap();
            let tokens = store
                .platform_dispatch_tokens(guest, "shared_default", &pin)
                .await;
            assert_eq!(tokens.is_ok(), allowed, "{accounts}: {tokens:?}");
        }
    }

    #[tokio::test]
    async fn platform_pin_rechecks_entitlement_and_key_generation() {
        use crate::platform_catalog::{Entry, Mutation};
        let (_root, app) = crate::runtime_tests::fixture().await;
        let user = app
            .store
            .create_user_account("pin_user", "fixture-only-password-hash")
            .await
            .unwrap();
        let user = user["user_id"].as_str().unwrap();
        app.store
            .update_account_access(user, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        app.store
            .set_agent_membership(
                user,
                "shared_default",
                crate::access::Relationship::Member,
                0,
            )
            .await
            .unwrap();
        let entry = Entry {
            id: "model".into(),
            display_name: "Pinned".into(),
            upstream_model: "deepseek-chat".into(),
            transport: crate::model_selection::Transport::DEEPSEEK,
            capabilities: BTreeSet::from(["text".into()]),
            bridge_client: None,
            bridge_route: None,
            compaction: Default::default(),
            effort: None,
            backups: Vec::new(),
            auto_resume_on_usage_reset: false,
            administrators_only: false,
        };
        app.store
            .mutate_platform_roster(
                0,
                Mutation::Draft {
                    entries: BTreeMap::from([("model".into(), entry)]),
                },
                "admin",
            )
            .await
            .unwrap();
        let source = Source {
            origin: Origin::Platform,
            entry_id: platform_id("model"),
        };
        app.store
            .platform_credential_set("model", 1, Some("fixture-first-key"), "admin")
            .await
            .unwrap();
        app.store
            .mutate_platform_roster(2, Mutation::Publish { rollback: None }, "admin")
            .await
            .unwrap();
        let pin = app.store.pin_platform_source(user, &source).await.unwrap();
        assert!(!serde_json::to_string(&pin)
            .unwrap()
            .contains("fixture-first-key"));
        assert_eq!(
            app.store
                .platform_dispatch_tokens(user, "shared_default", &pin)
                .await
                .unwrap()["api_key"],
            "fixture-first-key"
        );
        app.store
            .platform_credential_set("model", 3, Some("fixture-second-key"), "admin")
            .await
            .unwrap();
        app.store
            .mutate_platform_roster(4, Mutation::Publish { rollback: None }, "admin")
            .await
            .unwrap();
        // Promoted at Publish: the earlier pin keeps working with the new key.
        assert_eq!(
            app.store
                .platform_dispatch_tokens(user, "shared_default", &pin)
                .await
                .unwrap()["api_key"],
            "fixture-second-key"
        );
        let pin = app.store.pin_platform_source(user, &source).await.unwrap();
        app.store
            .set_agent_membership(
                user,
                "shared_default",
                crate::access::Relationship::Revoked,
                1,
            )
            .await
            .unwrap();
        assert!(app
            .store
            .platform_dispatch_tokens(user, "shared_default", &pin)
            .await
            .is_err());
        app.store
            .set_agent_membership(
                user,
                "shared_default",
                crate::access::Relationship::Member,
                2,
            )
            .await
            .unwrap();
        // Removing a model from the published catalog withdraws it from every account.
        app.store
            .mutate_platform_roster(
                5,
                Mutation::Draft {
                    entries: BTreeMap::new(),
                },
                "admin",
            )
            .await
            .unwrap();
        app.store
            .mutate_platform_roster(6, Mutation::Publish { rollback: None }, "admin")
            .await
            .unwrap();
        assert!(app
            .store
            .platform_dispatch_tokens(user, "shared_default", &pin)
            .await
            .is_err());
    }
}
