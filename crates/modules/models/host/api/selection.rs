//! Agent-scoped model administration. Installation oversight never implies credential ownership.
use crate::access::Principal;
use crate::access::Relationship;
#[cfg(test)]
use crate::account_catalog::AccountModelsStoreExt;
use crate::model_selection::Catalog;
use crate::model_selection::ModelSelectionStoreExt;
use crate::platform_catalog::PlatformModelsStoreExt;
use crate::State;
use crate::{Api, ApiError, App};
use axum::{
    extract::{Path, Query},
    http::StatusCode,
    routing::{get, post},
    Extension, Json, Router,
};
pub(crate) use model_draft::{default_model, set_default_model};
use serde_json::{json, Value};
use std::collections::HashMap;
use webagent_access_host_storage::AccessRepositoryStore;
#[cfg(test)]
use webagent_accounts_host::AccountsStore;
use webagent_app_models::ModelsAppExt;
pub use webagent_models::api::selection::{ApiKey, Discovery};
#[path = "model_draft.rs"]
mod model_draft;
#[path = "provider_test.rs"]
mod provider_test;

// MODEL-IDENTITY: reload account status before trusting the authenticated identity.
#[cfg(test)]
async fn principal(app: &App, identity: &Value) -> Result<Principal, ApiError> {
    webagent_models::api::selection::principal(&app.models_runtime(), identity)
        .await
        .map_err(Into::into)
}
fn denied() -> ApiError {
    ApiError(
        StatusCode::FORBIDDEN,
        "Agent or model administration unavailable".into(),
    )
}
// AGENT-AUTHORITY: resolve the requested tenant before opening model records.
async fn authority(
    app: &App,
    identity: &Value,
    agent: &str,
    write: bool,
) -> Result<Value, ApiError> {
    webagent_models::api::selection::authority(&app.models_runtime(), identity, agent, write)
        .await
        .map_err(Into::into)
}
// This projection contains only caller-owned records and grants for the selected agent.
// Unowned grants to other tenants are deliberately absent and cannot be overwritten.

// MODEL-VISIBILITY: members receive only roster entries within their live tier ceiling.

// MODEL-READ: the catalog projection excludes other tenants and private credentials.
async fn read(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Query(params): Query<HashMap<String, String>>,
) -> Api {
    webagent_models::api::selection::read(&app.models_runtime(), identity, params)
        .await
        .map_err(Into::into)
}
// MODEL-WRITE: serialize scoped merges; catalog and record revisions fence stale editors.
async fn save(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Query(params): Query<HashMap<String, String>>,
    Json(input): Json<Catalog>,
) -> Api {
    let clients = names_clients(input.entries.values());
    let owned = crate::harness_bridge::owned_client_ids(&app, &identity, clients).await?;
    webagent_models::api::selection::save(&app.models_runtime(), identity, params, input, &owned)
        .await
        .map_err(Into::into)
}
pub(crate) fn names_clients<'a>(
    mut entries: impl Iterator<Item = &'a webagent_models::model_selection::ModelEntry>,
) -> bool {
    entries.any(|e| !e.bridge_clients.is_empty())
}
// CONNECTION-VISIBILITY: status follows tenant grants and members' effective model availability.
async fn connection_status(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Api {
    webagent_models::api::selection::connection_status(&app.models_runtime(), identity, id, params)
        .await
        .map_err(Into::into)
}
// Reattach the owner's pending device code after a page reload. Draft
// connections have no roster entry yet, so connection status alone cannot
// recover their verification details.
async fn pending_subscription_authorization(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Query(params): Query<HashMap<String, String>>,
) -> Api {
    webagent_models::api::selection::pending_subscription_authorization(
        &app.models_runtime(),
        identity,
        params,
    )
    .await
    .map_err(Into::into)
}

// Subscription discovery is scoped to the selected owned connection.
/// #462: the model list moved to POST; the old GET says so.
async fn subscription_models_replaced() -> ApiError {
    ApiError(
        StatusCode::GONE,
        "This address was replaced by a POST with the request token; reload the page".into(),
    )
}

async fn subscription_models(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Api {
    webagent_models::api::selection::subscription_models(
        &app.models_runtime(),
        identity,
        id,
        params,
        &crate::model_discovery::Service,
    )
    .await
    .map_err(Into::into)
}

// CREDENTIAL-AUTHORIZATION: only the connection owner starts a private device flow.
async fn connection_authorize(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    webagent_models::api::selection::connection_authorize(&app.models_runtime(), identity, id)
        .await
        .map_err(Into::into)
}

// The connection owner may cancel a pending device flow without revoking a
// previously connected account. The polling task observes the cleared login.
async fn connection_authorization_reset(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    webagent_models::api::selection::connection_authorization_reset(
        &app.models_runtime(),
        identity,
        id,
    )
    .await
    .map_err(Into::into)
}

// The agent's owner may clear every owned subscription credential represented
// by its roster. Reset also cancels an owned draft flow for this agent, which
// may no longer have a visible row after a page reload.
async fn subscription_credentials_reset(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Query(params): Query<HashMap<String, String>>,
) -> Api {
    webagent_models::api::selection::subscription_credentials_reset(
        &app.models_runtime(),
        identity,
        params,
    )
    .await
    .map_err(Into::into)
}

// CREDENTIAL-ROTATION: only the owner can replace a secret and invalidate pinned references.
async fn connection_key(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<ApiKey>,
) -> Api {
    webagent_models::api::selection::connection_key(&app.models_runtime(), identity, id, body)
        .await
        .map_err(Into::into)
}

// TENANT-ROSTER: membership identities are visible only to this agent's administrators.
async fn members(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    let rights = authority(&app, &identity, &id, true).await?;
    Ok(Json(
        json!({"members":app.store.agent_memberships(&id).await?,"authority":rights}),
    ))
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MemberUpdate {
    user_id: String,
    relationship: Relationship,
    #[serde(default)]
    agent_administrator: bool,
    revision: u64,
}
// TENANT-ASSIGNMENT: storage rechecks actor authority and immutable ownership atomically.
async fn member_set(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<MemberUpdate>,
) -> Api {
    let guard = app.gate.lock().await;
    authority(&app, &identity, &id, true).await?;
    let result = app
        .store
        .assign_agent_membership(
            identity["_user_id"].as_str().unwrap_or(""),
            &body.user_id,
            &id,
            body.relationship,
            body.agent_administrator,
            body.revision,
        )
        .await
        .map_err(|_| {
            crate::conflict("Membership update rejected: check authority, account and revision")
        })?;
    drop(guard);
    // MEMBERSHIP-REVOCATION: stop queued and waiting work now; a running call finishes and the
    // next model call or tool call is refused by its live access check.
    crate::phase3_api::stop_user_runs(
        &app,
        &body.user_id,
        Some(&id),
        "membership in this agent changed",
    )
    .await?;
    Ok(Json(json!({"membership":result})))
}

// AGENT-VAULT: named API keys are owner-private records in the managed agent's database.
use webagent_models::api::credentials::{self as vault, Label, Save};
async fn credentials(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    vault::list(&app.models_runtime(), identity, Some(id))
        .await
        .map_err(Into::into)
}
async fn credential_save(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<Save>,
) -> Api {
    vault::save(&app.models_runtime(), identity, Some(id), body)
        .await
        .map_err(Into::into)
}
async fn credential_load(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<Label>,
) -> Api {
    vault::load(&app.models_runtime(), identity, Some(id), body)
        .await
        .map_err(Into::into)
}
async fn credential_delete(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<Label>,
) -> Api {
    vault::delete(&app.models_runtime(), identity, Some(id), body)
        .await
        .map_err(Into::into)
}

// Provider files are public catalog data (names, models, effort scales); no credentials.
async fn providers() -> Api {
    Ok(Json(
        json!({"providers":webagent_models::providers::load_all()?}),
    ))
}

/// Put the model ids paired clients reported in place of the provider file's listing when the
/// caller's bridge link has any. An empty report keeps the provider file's fallback listing.
fn merge_bridge_models(
    result: &mut Value,
    provider: webagent_models::provider::ProviderId,
    reported: &[String],
) -> Result<(), ApiError> {
    if reported.is_empty() {
        return Ok(());
    }
    let models = webagent_models::providers::bridge_models(provider, reported).map_err(|_| {
        ApiError(
            StatusCode::BAD_GATEWAY,
            "Provider discovery unavailable; check provider and credential".into(),
        )
    })?;
    if let Some(object) = result.as_object_mut() {
        object.insert("models".into(), json!(models));
    }
    Ok(())
}

async fn discover(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(input): Json<Discovery>,
) -> Api {
    let bridge_provider = input
        .connection_id
        .is_none()
        .then_some(input.provider)
        .flatten()
        .filter(|provider| provider.is_bridge());
    let Json(mut result) = webagent_models::api::selection::discover(
        &app.models_runtime(),
        identity.clone(),
        input,
        &crate::model_discovery::Service,
    )
    .await
    .map_err(ApiError::from)?;
    if let Some(provider) = bridge_provider {
        let reported = crate::harness_bridge::detected_models(&app, &identity, provider).await?;
        merge_bridge_models(&mut result, provider, &reported)?;
    }
    Ok(Json(result))
}

async fn health_check(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(input): Json<webagent_models::api::health::Request>,
) -> Api {
    webagent_models::api::health::check(&app.models_runtime(), identity, input)
        .await
        .map_err(Into::into)
}
async fn health_clear(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(input): Json<webagent_models::api::health::Request>,
) -> Api {
    webagent_models::api::health::clear(&app.models_runtime(), identity, input)
        .await
        .map_err(Into::into)
}

/// Nest only under the authenticated browser API (including its CSRF middleware).
pub fn router() -> Router<App> {
    Router::new()
        .route("/catalog", get(read).put(save))
        .route("/health/check", axum::routing::post(health_check))
        .route("/health/clear", axum::routing::post(health_clear))
        .route("/discovery", axum::routing::post(discover))
        .route("/providers", get(providers))
        .route(
            "/providers/test",
            axum::routing::post(provider_test::provider_test),
        )
        .route("/agents/{id}/members", get(members).put(member_set))
        .route(
            "/agents/{id}/model-draft",
            get(model_draft::read).put(model_draft::save),
        )
        .route(
            "/agents/{id}/model-draft/publish",
            axum::routing::post(model_draft::publish),
        )
        .route(
            "/agents/{id}/model-draft/discard",
            axum::routing::post(model_draft::discard),
        )
        .route(
            "/agents/{id}/model-draft/keys/{connection_id}",
            axum::routing::put(model_draft::key_set).delete(model_draft::key_delete),
        )
        .route(
            "/agents/{id}/credentials",
            get(credentials)
                .put(credential_save)
                .delete(credential_delete),
        )
        .route(
            "/agents/{id}/credentials/load",
            axum::routing::post(credential_load),
        )
        .route("/connections/{id}", get(connection_status))
        .route(
            "/connections/authorization/pending",
            get(pending_subscription_authorization),
        )
        // #462: it calls the subscription provider with the stored sign-in, so it is a POST.
        .route(
            "/connections/{id}/models",
            post(subscription_models).get(subscription_models_replaced),
        )
        .route(
            "/connections/{id}/api-key",
            axum::routing::put(connection_key),
        )
        .route(
            "/bridge/pairing",
            axum::routing::post(crate::harness_bridge::pairing_any),
        )
        .route("/bridge/clients", get(crate::harness_bridge::clients_any))
        .route(
            "/bridge/clients/{client}",
            axum::routing::delete(crate::harness_bridge::revoke_any),
        )
        .route(
            "/bridge/{provider}/pairing",
            axum::routing::post(crate::harness_bridge::pairing),
        )
        .route(
            "/bridge/{provider}/clients",
            get(crate::harness_bridge::clients),
        )
        .route(
            "/bridge/{provider}/clients/{client}",
            axum::routing::delete(crate::harness_bridge::revoke),
        )
        .route(
            "/connections/{id}/authorization",
            axum::routing::post(connection_authorize),
        )
        .route(
            "/connections/{id}/authorization/reset",
            axum::routing::post(connection_authorization_reset),
        )
        .route(
            "/connections/subscription/reset",
            axum::routing::post(subscription_credentials_reset),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account_catalog::AccountModelsStoreExt;
    use crate::agents_api::{create_agent, NewAgent};
    use crate::model_selection::ModelSelectionStoreExt;
    use crate::platform_catalog::PlatformModelsStoreExt;
    use crate::runtime_tests::{fixture, selection_fixture};
    #[tokio::test]
    async fn authorization_reset_is_owner_scoped_and_cancels_only_its_flow() {
        let (_root, app) = fixture().await;
        selection_fixture(&app).await;
        let admin = json!({"_user_id":"admin"});
        let outsider = json!({"_user_id":"other"});
        *app.login.write().await =
            Some(json!({"connection_id":"one","status":"pending","device_auth_id":"fixture"}));
        assert!(connection_authorization_reset(
            State(app.clone()),
            Extension(outsider),
            Path("one".into())
        )
        .await
        .is_err());
        assert_eq!(
            app.login.read().await.as_ref().unwrap()["status"],
            "pending"
        );
        let _ = connection_authorization_reset(
            State(app.clone()),
            Extension(admin.clone()),
            Path("two".into()),
        )
        .await
        .unwrap();
        assert_eq!(
            app.login.read().await.as_ref().unwrap()["status"],
            "pending"
        );
        let _ = connection_authorization_reset(
            State(app.clone()),
            Extension(admin.clone()),
            Path("one".into()),
        )
        .await
        .unwrap();
        assert!(app.login.read().await.is_none());
        let _ = connection_authorization_reset(
            State(app.clone()),
            Extension(admin),
            Path("one".into()),
        )
        .await
        .unwrap();
        assert!(app.login.read().await.is_none());
    }
    #[tokio::test]
    async fn pending_authorization_reuses_its_code_without_rotating_credentials() {
        let (_root, app) = fixture().await;
        selection_fixture(&app).await;
        let identity = json!({"_user_id":"admin"});
        let before = app
            .store
            .model_catalog_of("admin")
            .await
            .unwrap()
            .connections["one"]
            .credential_ref
            .clone();
        *app.login.write().await = Some(json!({"connection_id":"one","status":"pending",
            "device_auth_id":"fixture","verification_url":"https://example.invalid/verify","user_code":"FIXTURE"}));
        let Json(reused) = connection_authorize(
            State(app.clone()),
            Extension(identity.clone()),
            Path("one".into()),
        )
        .await
        .unwrap();
        assert_eq!(reused["user_code"], "FIXTURE");
        let Json(pending) = pending_subscription_authorization(
            State(app.clone()),
            Extension(identity.clone()),
            Query(HashMap::new()),
        )
        .await
        .unwrap();
        assert_eq!(pending["pending"], true);
        assert_eq!(pending["connection_id"], "one");
        assert_eq!(pending["user_code"], "FIXTURE");
        assert_eq!(
            app.store
                .model_catalog_of("admin")
                .await
                .unwrap()
                .connections["one"]
                .credential_ref,
            before
        );
        app.login.write().await.as_mut().unwrap()["connection_id"] = json!("two");
        assert_eq!(
            connection_authorize(State(app.clone()), Extension(identity), Path("one".into()))
                .await
                .unwrap_err()
                .0,
            StatusCode::CONFLICT
        );
        assert_eq!(
            app.store
                .model_catalog_of("admin")
                .await
                .unwrap()
                .connections["one"]
                .credential_ref,
            before
        );
    }
    #[tokio::test]
    async fn subscription_reset_detaches_agent_credentials_and_cancels_own_pending_flow() {
        let (_root, app) = fixture().await;
        selection_fixture(&app).await;
        let admin = json!({"_user_id":"admin"});
        let other = json!({"_user_id":"other"});
        let before = app.store.model_catalog_of("admin").await.unwrap();
        *app.login.write().await =
            Some(json!({"connection_id":"two","status":"pending","device_auth_id":"fixture"}));
        assert!(subscription_credentials_reset(
            State(app.clone()),
            Extension(other),
            Query(HashMap::new())
        )
        .await
        .is_err());
        assert_eq!(
            app.store
                .model_catalog_of("admin")
                .await
                .unwrap()
                .connections["one"]
                .credential_ref,
            before.connections["one"].credential_ref
        );
        let Json(result) = subscription_credentials_reset(
            State(app.clone()),
            Extension(admin.clone()),
            Query(HashMap::new()),
        )
        .await
        .unwrap();
        assert_eq!(result["connection_ids"], json!(["one", "two"]));
        let after = app.store.model_catalog_of("admin").await.unwrap();
        for id in ["one", "two"] {
            assert_ne!(
                after.connections[id].credential_ref,
                before.connections[id].credential_ref
            );
            let Json(status) = connection_status(
                State(app.clone()),
                Extension(admin.clone()),
                Path(id.into()),
                Query(HashMap::new()),
            )
            .await
            .unwrap();
            assert_eq!(status["connected"], false);
        }
        assert!(app.login.read().await.is_none());
        assert_eq!(
            after.agent_models["shared_default"].entry_ids,
            before.agent_models["shared_default"].entry_ids
        );
    }
    #[tokio::test]
    async fn subscription_status_shows_saved_email_only_to_credential_owner() {
        let (_root, app) = fixture().await;
        let catalog = selection_fixture(&app).await;
        let reference = &catalog.connections["one"].credential_ref;
        app.store
            .put_model_credential(
                "admin",
                reference,
                &json!({"access_token":"fixture-token","email":"owner@example.test"}),
            )
            .await
            .unwrap();
        let owner = json!({"_user_id":"admin"});
        let Json(status) = connection_status(
            State(app.clone()),
            Extension(owner),
            Path("one".into()),
            Query(HashMap::new()),
        )
        .await
        .unwrap();
        assert_eq!(status["connected"], true);
        assert_eq!(status["account_email"], "owner@example.test");
        assert!(!status.to_string().contains("fixture-token"));
        let outsider = json!({"_user_id":"other"});
        assert!(connection_status(
            State(app),
            Extension(outsider),
            Path("one".into()),
            Query(HashMap::new())
        )
        .await
        .is_err());
    }
    // LOCAL-MODELS: a published local model is offered to every agent with no adoption step,
    // stored only when a saved roster uses it, and refused at dispatch once unpublished.
    #[tokio::test]
    async fn published_local_models_are_offered_and_kept_only_when_used() {
        use crate::model_selection::{ModelRole, RoleAssignment, Transport};
        use crate::platform_catalog::{Entry, Mutation};
        use std::collections::{BTreeMap, BTreeSet};
        let (_root, app) = fixture().await;
        selection_fixture(&app).await;
        let admin = json!({"_user_id":"admin"});
        let id = "platform:laya";
        let entry = Entry {
            id: "laya".into(),
            display_name: "Laya".into(),
            upstream_model: "laya".into(),
            transport: Transport::Local,
            capabilities: BTreeSet::from(["decision".into()]),
            bridge_client: None,
            bridge_route: None,
            compaction: Default::default(),
            effort: None,
            backups: Vec::new(),
            auto_resume_on_usage_reset: false,
            administrators_only: false,
        };
        let publish = |entries: BTreeMap<String, Entry>, expected: u64| {
            let app = app.clone();
            async move {
                let store = &app.store;
                store
                    .mutate_platform_roster(expected, Mutation::Draft { entries }, "admin")
                    .await
                    .unwrap();
                store
                    .mutate_platform_roster(
                        expected + 1,
                        Mutation::Publish { rollback: None },
                        "admin",
                    )
                    .await
                    .unwrap();
            }
        };
        let view = |agent: &'static str| {
            let (app, admin) = (app.clone(), admin.clone());
            async move {
                read(State(app), Extension(admin), agent_query(agent))
                    .await
                    .unwrap()
                    .0
            }
        };
        let store = |input: Catalog, agent: &'static str| {
            let (app, admin) = (app.clone(), admin.clone());
            async move {
                let _ = save(
                    State(app),
                    Extension(admin),
                    agent_query(agent),
                    Json(input),
                )
                .await
                .unwrap();
            }
        };
        let offered = |view: &Value| {
            view["available_entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e == id)
        };
        publish(BTreeMap::from([("laya".into(), entry)]), 0).await;
        let first = view("agent-a").await;
        assert!(offered(&first));
        assert!(!app
            .store
            .model_catalog_of("admin")
            .await
            .unwrap()
            .entries
            .contains_key(id));
        // Saving a roster that does not use it stores nothing.
        store(
            serde_json::from_value(first["catalog"].clone()).unwrap(),
            "agent-a",
        )
        .await;
        assert!(!app
            .store
            .model_catalog_of("admin")
            .await
            .unwrap()
            .entries
            .contains_key(id));
        // Appointed as the Decision model, it is stored for that agent.
        let mut input: Catalog =
            serde_json::from_value(view("agent-a").await["catalog"].clone()).unwrap();
        let roster = input.agent_models.get_mut("agent-a").unwrap();
        roster.entry_ids.push(id.into());
        roster
            .roles
            .insert(ModelRole::Decision, RoleAssignment::new(id));
        store(input, "agent-a").await;
        // As a backup of another agent's model, it is stored for that agent too.
        let mut input: Catalog =
            serde_json::from_value(view("shared_default").await["catalog"].clone()).unwrap();
        let roster = input.agent_models.get_mut("shared_default").unwrap();
        roster.entry_ids.push(id.into());
        roster
            .aliases
            .entry("one".into())
            .or_default()
            .push(id.into());
        store(input, "shared_default").await;
        let stored = app.store.model_catalog_of("admin").await.unwrap();
        assert_eq!(
            stored.entries[id].allowed_agents,
            BTreeSet::from(["agent-a".to_owned(), "shared_default".to_owned()])
        );
        let pin = stored.platform_sources[id].clone();
        assert_eq!(
            app.store
                .platform_dispatch_tokens("admin", "agent-a", &pin)
                .await
                .unwrap(),
            json!({})
        );
        // Unpublished, it is no longer available and dispatch refuses it.
        publish(BTreeMap::new(), 2).await;
        assert!(!offered(&view("agent-a").await));
        assert!(app
            .store
            .platform_dispatch_tokens("admin", "agent-a", &pin)
            .await
            .is_err());
    }
    #[tokio::test]
    async fn only_administrators_create_loadtest_connections() {
        let (_root, app) = fixture().await;
        let catalog = selection_fixture(&app).await;
        let user = tenant_user(&app, "loadtest-tenant").await;
        let identity = json!({"_user_id":user});
        let Json(created) = create_agent(
            State(app.clone()),
            Extension(identity.clone()),
            Json(NewAgent {
                client_request_id: "loadtest-tenant-agent".into(),
                name: "Tenant".into(),
                description: None,
            }),
        )
        .await
        .unwrap();
        let agent = created["id"].as_str().unwrap();
        let attempt = |transport| {
            let (app, identity, catalog, user) =
                (app.clone(), identity.clone(), catalog.clone(), user.clone());
            async move {
                let view = read(
                    State(app.clone()),
                    Extension(identity.clone()),
                    agent_query(agent),
                )
                .await
                .unwrap()
                .0;
                let mut input: Catalog = serde_json::from_value(view["catalog"].clone()).unwrap();
                let mut connection = catalog.connections["one"].clone();
                connection.id = "tenant-connection".into();
                connection.owner_id = user;
                connection.revision = 1;
                connection.allowed_agents = Default::default();
                connection.transport = transport;
                input.connections.insert(connection.id.clone(), connection);
                save(
                    State(app),
                    Extension(identity),
                    agent_query(agent),
                    Json(input),
                )
                .await
            }
        };
        let before = app.store.model_catalog_of("admin").await.unwrap();
        assert!(attempt(crate::model_selection::Transport::Loadtest)
            .await
            .is_err());
        assert_eq!(app.store.model_catalog_of("admin").await.unwrap(), before);
        // The same connection with an ordinary provider is accepted: the refusal is the rule's.
        let _ = attempt(crate::model_selection::Transport::DEEPSEEK)
            .await
            .unwrap();
    }
    /// An agent's models are its owner's: an administrator's model granted to another
    /// owner's agent is refused, and that agent's owner cannot put it on the roster.
    #[tokio::test]
    async fn an_administrators_model_cannot_be_granted_to_another_owners_agent() {
        let (_root, app) = fixture().await;
        let mut catalog = selection_fixture(&app).await;
        let user = tenant_user(&app, "loadtest-granted").await;
        let identity = json!({"_user_id":user});
        let Json(created) = create_agent(
            State(app.clone()),
            Extension(identity.clone()),
            Json(NewAgent {
                client_request_id: "loadtest-granted-agent".into(),
                name: "Tenant".into(),
                description: None,
            }),
        )
        .await
        .unwrap();
        let agent = created["id"].as_str().unwrap();
        let before = app.store.model_catalog_of("admin").await.unwrap();
        catalog
            .connections
            .get_mut("one")
            .unwrap()
            .allowed_agents
            .insert(agent.into());
        catalog
            .entries
            .get_mut("one")
            .unwrap()
            .allowed_agents
            .insert(agent.into());
        assert!(app
            .store
            .save_model_catalog(&catalog, catalog.revision)
            .await
            .is_err());
        assert_eq!(app.store.model_catalog_of("admin").await.unwrap(), before);
        // The tenant's page offers none of the administrator's models, and naming one is refused.
        let view = read(
            State(app.clone()),
            Extension(identity.clone()),
            agent_query(agent),
        )
        .await
        .unwrap()
        .0;
        let mut input: Catalog = serde_json::from_value(view["catalog"].clone()).unwrap();
        assert!(input.entries.is_empty());
        input.agent_models.insert(
            agent.into(),
            serde_json::from_value(json!({"agent_id":agent,"owner_id":user,"revision":1,
                "entry_ids":["one"],"roles":{"standard":{"entry_id":"one"}}}))
            .unwrap(),
        );
        assert!(save(
            State(app.clone()),
            Extension(identity.clone()),
            agent_query(agent),
            Json(input),
        )
        .await
        .is_err());
    }
    #[tokio::test]
    async fn byo_disabled_blocks_credential_writes_without_mutating_catalog() {
        let (_root, app) = fixture().await;
        let catalog = selection_fixture(&app).await;
        let mut tier = app.store.entitlement_tier("free").await.unwrap().unwrap();
        let revision = tier.revision;
        tier.model_policy = Some(crate::access::ModelPolicy {
            allow_byo: false,
            max_byo_entries: 0,
        });
        app.store
            .save_entitlement_tier(tier, revision)
            .await
            .unwrap();
        let user = tenant_user(&app, "byo-disabled").await;
        let account = app.store.account_by_id(&user).await.unwrap().unwrap();
        app.store
            .update_account_access(
                &user,
                account["access_revision"].as_u64().unwrap(),
                crate::access::AccountStatus::Active,
                "free",
            )
            .await
            .unwrap();
        // Ownership is immutable; use a fresh ordinary-account connection instead.
        // In the account's own partition.
        let mut connection = catalog.connections["one"].clone();
        connection.id = "ordinary-byo".into();
        connection.owner_id = user.clone();
        connection.revision = 1;
        connection.allowed_agents.clear();
        let mut next = app.store.model_catalog_of(&user).await.unwrap();
        next.connections.insert(connection.id.clone(), connection);
        let catalog = app
            .store
            .save_model_catalog(&next, next.revision)
            .await
            .unwrap();
        let identity = json!({"_user_id":user});
        let caller = principal(&app, &identity).await.unwrap();
        assert!(byo_credential_permission(&app, &caller).await.is_err());
        // Nor may they use a provider of their own.
        let own = json!({"provider":"custom","api_key":concat!("fixture-", "value"),
            "custom":{"base_url":"https://llm.example.com/v1","api_style":"openai"}});
        let listing = discover(
            State(app.clone()),
            Extension(identity.clone()),
            Json(serde_json::from_value(own).unwrap()),
        );
        assert_eq!(listing.await.unwrap_err().0, StatusCode::FORBIDDEN);
        let vault: Save = serde_json::from_value(json!({"label":"Mine","provider":"custom",
            "base_url":"https://llm.example.com/v1","api_style":"openai",
            "api_key":concat!("fixture-", "value")}))
        .unwrap();
        let saved = vault::save(&app.models_runtime(), identity.clone(), None, vault).await;
        assert!(saved.is_err());
        assert!(connection_authorize(
            State(app.clone()),
            Extension(identity.clone()),
            Path("ordinary-byo".into())
        )
        .await
        .is_err());
        assert!(connection_key(
            State(app.clone()),
            Extension(identity),
            Path("ordinary-byo".into()),
            Json(ApiKey {
                api_key: "fixture-no-network-key".into(),
                custom: None,
            })
        )
        .await
        .is_err());
        assert_eq!(app.store.model_catalog_of(&user).await.unwrap(), catalog);
    }
    #[tokio::test]
    async fn deepseek_keys_are_validated_encrypted_scoped_and_not_returned() {
        let (_root, app) = fixture().await;
        let mut catalog = selection_fixture(&app).await;
        catalog.connections.get_mut("one").unwrap().transport =
            crate::model_selection::Transport::DEEPSEEK;
        app.store
            .save_model_catalog(&catalog, catalog.revision)
            .await
            .unwrap();
        let identity = json!({"_user_id":"admin"});
        let result = connection_key(
            State(app.clone()),
            Extension(identity.clone()),
            Path("one".into()),
            Json(ApiKey {
                api_key: "bad key".into(),
                custom: None,
            }),
        )
        .await;
        assert!(result.is_err());
        assert!(connection_key(
            State(app.clone()),
            Extension(identity.clone()),
            Path("two".into()),
            Json(ApiKey {
                api_key: "test-key-no-network".into(),
                custom: None,
            })
        )
        .await
        .is_err());
        assert!(connection_authorize(
            State(app.clone()),
            Extension(identity.clone()),
            Path("one".into())
        )
        .await
        .is_err());
        let Json(result) = connection_key(
            State(app.clone()),
            Extension(identity.clone()),
            Path("one".into()),
            Json(ApiKey {
                api_key: "test-key-no-network".into(),
                custom: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(result, json!({"saved":true}));
        let catalog = app.store.model_catalog_of("admin").await.unwrap();
        let reference = &catalog.connections["one"].credential_ref;
        assert_eq!(
            app.store
                .model_credential("admin", reference)
                .await
                .unwrap()
                .unwrap()["api_key"],
            "test-key-no-network"
        );
        let Json(status) = connection_status(
            State(app.clone()),
            Extension(identity.clone()),
            Path("one".into()),
            Query(HashMap::new()),
        )
        .await
        .unwrap();
        assert_eq!(status["connected"], true);
        assert!(!status.to_string().contains("test-key"));
        assert!(!serde_json::to_string(&catalog)
            .unwrap()
            .contains("test-key"));
        let mut catalog = catalog;
        catalog.connections.get_mut("one").unwrap().revoked = true;
        app.store
            .save_model_catalog(&catalog, catalog.revision)
            .await
            .unwrap();
        assert!(connection_key(
            State(app.clone()),
            Extension(identity),
            Path("one".into()),
            Json(ApiKey {
                api_key: "test-key-no-network".into(),
                custom: None,
            })
        )
        .await
        .is_err());
    }

    /// A person's own provider: its address and format are sealed with the key, a new key alone
    /// keeps them, and only the owner sees them.
    #[tokio::test]
    async fn an_own_provider_keeps_its_address_with_its_key() {
        use webagent_models::custom::Custom;
        use webagent_models::provider::ProviderId;
        let (_root, app) = fixture().await;
        let mut catalog = selection_fixture(&app).await;
        catalog.connections.get_mut("one").unwrap().transport = ProviderId::CUSTOM;
        app.store
            .save_model_catalog(&catalog, catalog.revision)
            .await
            .unwrap();
        let admin = json!({"_user_id":"admin"});
        let save = |api_key: &str, base_url: Option<&str>| {
            let custom = base_url.map(|base_url| Custom {
                base_url: base_url.into(),
                api_style: webagent_models::providers::ApiStyle::Anthropic,
            });
            let api_key = api_key.to_owned();
            connection_key(
                State(app.clone()),
                Extension(admin.clone()),
                Path("one".into()),
                Json(ApiKey { api_key, custom }),
            )
        };
        let sealed = || async {
            let catalog = app.store.model_catalog_of("admin").await.unwrap();
            let reference = &catalog.connections["one"].credential_ref;
            app.store
                .model_credential("admin", reference)
                .await
                .unwrap()
                .unwrap()
        };
        assert!(save("first-fixture", None).await.is_err(), "no address yet");
        assert!(save("first-fixture", Some("https://10.0.0.1/v1"))
            .await
            .is_err());
        save("first-fixture", Some("https://llm.example.com/v1/"))
            .await
            .unwrap();
        save("second-fixture", None).await.unwrap();
        assert_eq!(
            sealed().await,
            json!({"api_key":concat!("second-", "fixture"),"host":"https://llm.example.com",
                "base_url":"https://llm.example.com/v1","api_style":"anthropic"})
        );
        // Another provider's key never takes an address.
        let mut catalog = app.store.model_catalog_of("admin").await.unwrap();
        catalog.connections.get_mut("two").unwrap().transport = ProviderId::OPENROUTER;
        let catalog = app
            .store
            .save_model_catalog(&catalog, catalog.revision)
            .await
            .unwrap();
        let elsewhere = ApiKey {
            api_key: concat!("third-", "fixture").into(),
            custom: Some(Custom {
                base_url: "https://llm.example.com/v1".into(),
                api_style: webagent_models::providers::ApiStyle::Openai,
            }),
        };
        assert!(connection_key(
            State(app.clone()),
            Extension(admin.clone()),
            Path("two".into()),
            Json(elsewhere),
        )
        .await
        .is_err());
        let member = tenant_user(&app, "other-member").await;
        app.store
            .set_agent_membership(&member, "agent-a", Relationship::Member, 0)
            .await
            .unwrap();
        let runtime = app.models_runtime();
        let view = |user: String| {
            let (runtime, catalog) = (&runtime, &catalog);
            async move {
                let identity = json!({"_user_id":user});
                let Json(view) = webagent_models::api::selection::response(
                    runtime, &identity, "agent-a", catalog,
                )
                .await
                .unwrap();
                view
            }
        };
        let own = view("admin".into()).await;
        assert_eq!(
            own["custom"],
            json!({"one":{"base_url":"https://llm.example.com/v1","api_style":"anthropic",
                "untested":true}})
        );
        assert!(!own.to_string().contains("second-fixture"));
        let other = view(member).await;
        assert_eq!(other["custom"], json!({}));
        assert!(!other.to_string().contains("llm.example.com"));
    }

    // TENANT-API-FIXTURE: use real encrypted stores; no network or live account data.
    #[tokio::test]
    async fn discovery_rejects_forged_credentials_and_endpoint_overrides_without_network() {
        let (_root, app) = fixture().await;
        assert!(serde_json::from_value::<Discovery>(
            json!({"provider":"openrouter","api_key":"secret-key","base_url":"http://127.0.0.1"})
        )
        .is_err());
        let identity = json!({"_user_id":"admin"});
        assert!(discover(
            State(app.clone()),
            Extension(identity.clone()),
            Json(Discovery {
                provider: None,
                api_key: None,
                connection_id: Some("not-owned".into()),
                custom: None,
            })
        )
        .await
        .is_err());
        assert!(discover(
            State(app),
            Extension(identity),
            Json(Discovery {
                provider: Some(crate::provider::ProviderId::OPENROUTER),
                api_key: Some("secret-key".into()),
                connection_id: Some("ambiguous".into()),
                custom: None,
            })
        )
        .await
        .is_err());
    }
    #[tokio::test]
    async fn bridge_discovery_uses_client_reported_models_and_falls_back_to_the_provider_file() {
        let (_root, app) = fixture().await;
        let identity = json!({"_user_id":"admin"});
        let Json(fallback) = discover(
            State(app.clone()),
            Extension(identity),
            Json(Discovery {
                provider: Some(crate::provider::ProviderId::OpencodeBridge),
                api_key: Some("test-key-no-network".into()),
                connection_id: None,
                custom: None,
            }),
        )
        .await
        .unwrap();
        // The provider file is live: whichever model it lists first stands for a listed one.
        let listed = fallback["models"][0].clone();
        let listed_id = listed["id"].as_str().unwrap().to_owned();
        let mut merged = fallback.clone();
        merge_bridge_models(
            &mut merged,
            crate::provider::ProviderId::OpencodeBridge,
            &[listed_id.clone(), "vendor/unlisted-model".into()],
        )
        .unwrap();
        let rows = merged["models"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["id"], listed_id);
        assert_eq!(rows[0]["free"], listed["free"]);
        assert_eq!(rows[1]["id"], "vendor/unlisted-model");
        assert_eq!(rows[1]["name"], "vendor/unlisted-model");
        let mut unchanged = fallback.clone();
        merge_bridge_models(
            &mut unchanged,
            crate::provider::ProviderId::OpencodeBridge,
            &[],
        )
        .unwrap();
        assert_eq!(unchanged, fallback);
    }
    #[tokio::test]
    async fn typesafe_discovery_accepts_decision_model_without_chat_endpoint() {
        let (_root, app) = fixture().await;
        let identity = json!({"_user_id":"admin"});
        let Json(result) = discover(
            State(app),
            Extension(identity),
            Json(Discovery {
                provider: Some(crate::provider::ProviderId::Typesafe),
                api_key: Some("test-key-no-network".into()),
                connection_id: None,
                custom: None,
            }),
        )
        .await
        .unwrap();
        let model = &result["models"][0];
        assert_eq!(model["id"], "jev-latest");
        assert_eq!(model["decision_capable"], true);
        assert_eq!(model["text_capable"], false);
    }
    #[tokio::test]
    async fn new_agent_uses_account_default_without_reseeding_existing_rosters() {
        let (_root, app) = fixture().await;
        let catalog = app.store.model_catalog_of("admin").await.unwrap();
        let entry = catalog
            .entries
            .values()
            .find(|e| e.owner_id == "admin")
            .unwrap();
        let id = entry.id.clone();
        let mut preferences = app.store.account_model_preferences("admin").await.unwrap();
        preferences.default_entry_id = Some(crate::account_catalog::byo_id(&id));
        app.store
            .save_account_model_preferences("admin", &preferences)
            .await
            .unwrap();
        let identity = json!({"_user_id":"admin"});
        let input = || NewAgent {
            client_request_id: "seeded-creation".into(),
            name: "Seeded".into(),
            description: None,
        };
        let Json(created) = create_agent(
            State(app.clone()),
            Extension(identity.clone()),
            Json(input()),
        )
        .await
        .unwrap();
        assert_eq!(created["assignment_required"], false);
        let agent = created["id"].as_str().unwrap();
        let mut catalog = app.store.model_catalog_of("admin").await.unwrap();
        assert_eq!(
            catalog.agent_models[agent].roles[&crate::model_selection::ModelRole::Standard]
                .entry_id,
            id
        );
        let Json(retry) = create_agent(State(app.clone()), Extension(identity), Json(input()))
            .await
            .unwrap();
        assert_eq!(retry, created);
        assert_eq!(app.store.model_catalog_of("admin").await.unwrap(), catalog);
        catalog.agent_models.get_mut(agent).unwrap().roles.clear();
        let cleared = app
            .store
            .save_model_catalog(&catalog, catalog.revision)
            .await
            .unwrap();
        assert!(!app
            .store
            .seed_new_agent_default("admin", agent)
            .await
            .unwrap());
        assert_eq!(app.store.model_catalog_of("admin").await.unwrap(), cleared);
    }
    async fn tenant_user(app: &App, name: &str) -> String {
        let account = app
            .store
            .create_user_account(name, "long-hash-placeholder")
            .await
            .unwrap();
        let id = account["user_id"].as_str().unwrap();
        app.store
            .update_account_access(
                id,
                1,
                crate::access::AccountStatus::Active,
                app.store.full_user_tier().await,
            )
            .await
            .unwrap();
        id.to_owned()
    }
    fn agent_query(agent: &str) -> Query<HashMap<String, String>> {
        Query(HashMap::from([("agent_id".into(), agent.into())]))
    }
    // TENANT-API-PRIVACY: grants, roster, tier and administrator checks compose independently.
    #[tokio::test]
    async fn tenant_members_cannot_edit_or_read_private_model_connections() {
        let (_root, app) = fixture().await;
        let mut catalog = selection_fixture(&app).await;
        let owner = tenant_user(&app, "tenant-owner").await;
        let member = tenant_user(&app, "tenant-member").await;
        let outsider = tenant_user(&app, "outsider").await;
        let identity = json!({"_user_id":owner});
        let Json(created) = create_agent(
            State(app.clone()),
            Extension(identity.clone()),
            Json(NewAgent {
                client_request_id: "tenant-api".into(),
                name: "Tenant".into(),
                description: None,
            }),
        )
        .await
        .unwrap();
        let agent = created["id"].as_str().unwrap();
        // The administrator keeps a private connection on their own agent.
        let mut private = catalog.connections["one"].clone();
        private.id = "private".into();
        private.allowed_agents = std::collections::BTreeSet::from(["agent-a".into()]);
        catalog.connections.insert("private".into(), private);
        app.store
            .save_model_catalog(&catalog, catalog.revision)
            .await
            .unwrap();
        // The tenant owner's own two connections are granted; only one is on the roster.
        let admin_catalog = catalog;
        let mut catalog = app.store.model_catalog_of(&owner).await.unwrap();
        for id in ["one", "two"] {
            let mut connection = admin_catalog.connections[id].clone();
            connection.owner_id = owner.clone();
            connection.allowed_agents = std::collections::BTreeSet::from([agent.into()]);
            catalog.connections.insert(id.into(), connection);
            let mut entry = admin_catalog.entries[id].clone();
            entry.owner_id = owner.clone();
            entry.allowed_agents = std::collections::BTreeSet::from([agent.into()]);
            catalog.entries.insert(id.into(), entry);
            app.store
                .put_model_credential(
                    &owner,
                    &admin_catalog.connections[id].credential_ref,
                    &json!({"access_token":"fixture-only"}),
                )
                .await
                .unwrap();
        }
        let mut roster = admin_catalog.agent_models["agent-a"].clone();
        roster.agent_id = agent.into();
        roster.owner_id = owner.clone();
        roster.revision = 1;
        roster.entry_ids = vec!["one".into()];
        roster.roles = std::collections::BTreeMap::from([(
            crate::model_selection::ModelRole::Standard,
            crate::model_selection::RoleAssignment::new("one"),
        )]);
        roster.aliases.clear();
        catalog.agent_models.insert(agent.into(), roster);
        catalog = app
            .store
            .save_model_catalog(&catalog, catalog.revision)
            .await
            .unwrap();
        app.store
            .assign_agent_membership(&owner, &member, agent, Relationship::Member, false, 0)
            .await
            .unwrap();
        let member_identity = json!({"_user_id":member});
        // The Models page is operator-only.
        assert!(matches!(
            read(
                State(app.clone()),
                Extension(member_identity.clone()),
                agent_query(agent),
            )
            .await,
            Err(ApiError(StatusCode::FORBIDDEN, _))
        ));
        assert!(matches!(
            save(
                State(app.clone()),
                Extension(member_identity.clone()),
                agent_query(agent),
                Json(scoped(&catalog, &member, agent))
            )
            .await,
            Err(ApiError(StatusCode::FORBIDDEN, _))
        ));
        assert!(matches!(
            read(
                State(app.clone()),
                Extension(json!({"_user_id":outsider})),
                agent_query(agent)
            )
            .await,
            Err(ApiError(StatusCode::FORBIDDEN, _))
        ));
        assert!(matches!(
            members(
                State(app.clone()),
                Extension(member_identity.clone()),
                Path(agent.into())
            )
            .await,
            Err(ApiError(StatusCode::FORBIDDEN, _))
        ));
        assert!(connection_status(
            State(app.clone()),
            Extension(member_identity.clone()),
            Path("one".into()),
            agent_query(agent)
        )
        .await
        .is_ok());
        assert!(connection_status(
            State(app.clone()),
            Extension(member_identity.clone()),
            Path("two".into()),
            agent_query(agent)
        )
        .await
        .is_err());
        assert!(connection_status(
            State(app.clone()),
            Extension(identity.clone()),
            Path("private".into()),
            agent_query(agent)
        )
        .await
        .is_err());
        // Another owner's connection is out of reach: the tenant owner cannot set its key.
        assert!(connection_key(
            State(app.clone()),
            Extension(identity.clone()),
            Path("private".into()),
            Json(ApiKey {
                api_key: "valid-fixture-secret".into(),
                custom: None,
            })
        )
        .await
        .is_err());
        assert!(connection_authorize(
            State(app.clone()),
            Extension(identity),
            Path("private".into())
        )
        .await
        .is_err());
        // The agent owner pays: the member's own tier does not decide, the owner's does.
        let lower = |user: String| {
            let app = app.clone();
            async move {
                let revision = app.store.account_by_id(&user).await.unwrap().unwrap()
                    ["access_revision"]
                    .as_u64()
                    .unwrap();
                app.store
                    .update_account_access(
                        &user,
                        revision,
                        crate::access::AccountStatus::Active,
                        "free",
                    )
                    .await
                    .unwrap();
            }
        };
        lower(member.clone()).await;
        assert!(connection_status(
            State(app.clone()),
            Extension(member_identity.clone()),
            Path("one".into()),
            agent_query(agent)
        )
        .await
        .is_ok());
        assert!(matches!(
            read(State(app), Extension(member_identity), agent_query(agent)).await,
            Err(ApiError(StatusCode::FORBIDDEN, _))
        ));
    }
    // TENANT-API-MUTATION: scoped editors cannot forge shared references or overwrite newer revisions.
    #[tokio::test]
    async fn scoped_catalog_rejects_reference_forgery_and_stale_revisions() {
        let (_root, app) = fixture().await;
        let catalog = selection_fixture(&app).await;
        let manager = tenant_user(&app, "delegated-manager").await;
        app.store
            .assign_agent_membership("admin", &manager, "agent-a", Relationship::Member, true, 0)
            .await
            .unwrap();
        let identity = json!({"_user_id":manager});
        let mut forged = scoped(&catalog, &manager, "agent-a");
        forged.connections.get_mut("one").unwrap().credential_ref = "credential:two".into();
        assert!(matches!(
            save(
                State(app.clone()),
                Extension(identity.clone()),
                agent_query("agent-a"),
                Json(forged)
            )
            .await,
            Err(ApiError(StatusCode::FORBIDDEN, _))
        ));
        let original = scoped(&catalog, &manager, "agent-a");
        let mut forged = original.clone();
        forged.entries.get_mut("one").unwrap().connection_id = "two".into();
        assert!(matches!(
            save(
                State(app.clone()),
                Extension(identity.clone()),
                agent_query("agent-a"),
                Json(forged)
            )
            .await,
            Err(ApiError(StatusCode::FORBIDDEN, _))
        ));
        // Only the agent's owner changes its models: even a valid round trip by an agent
        // administrator is refused and changes nothing.
        assert!(matches!(
            save(
                State(app.clone()),
                Extension(identity.clone()),
                agent_query("agent-a"),
                Json(original.clone()),
            )
            .await,
            Err(ApiError(StatusCode::FORBIDDEN, _))
        ));
        let persisted = app.store.model_catalog_of("admin").await.unwrap();
        assert_eq!(persisted, catalog);
        // The owner's stale revision is a conflict.
        let mut stale = scoped(&persisted, "admin", "agent-a");
        stale.revision = 0;
        assert!(matches!(
            save(
                State(app.clone()),
                Extension(json!({"_user_id":"admin"})),
                agent_query("agent-a"),
                Json(stale)
            )
            .await,
            Err(ApiError(StatusCode::CONFLICT, _))
        ));
        let mut forged = scoped(&persisted, "admin", "agent-a");
        forged.connections.get_mut("one").unwrap().credential_ref = "credential:two".into();
        assert!(matches!(
            save(
                State(app),
                Extension(json!({"_user_id":"admin"})),
                agent_query("agent-a"),
                Json(forged)
            )
            .await,
            Err(ApiError(StatusCode::BAD_REQUEST, _))
        ));
    }
}

#[cfg(test)]
use webagent_models::api::selection::scoped;
#[cfg(test)]
async fn byo_credential_permission(app: &App, caller: &Principal) -> Result<(), ApiError> {
    webagent_models::api::selection::byo_credential_permission(&app.models_runtime(), caller)
        .await
        .map_err(Into::into)
}
