//! Account model preferences. Browser auth/CSRF are supplied by the owning router.
use crate::account_catalog::AccountModelsStoreExt;
use crate::State;
use crate::{account_catalog::Preferences, Api, App};
use axum::{Extension, Json};
use serde_json::Value;
use webagent_app_models::ModelsAppExt;
pub use webagent_models::api::account_catalog::DefaultUpdate;
pub async fn read(State(app): State<App>, Extension(identity): Extension<Value>) -> Api {
    webagent_models::api::account_catalog::read(&app.models_runtime(), identity)
        .await
        .map_err(Into::into)
}
pub async fn save(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(input): Json<Preferences>,
) -> Api {
    webagent_models::api::account_catalog::save(&app.models_runtime(), identity, input)
        .await
        .map_err(Into::into)
}

/// A narrow write avoids replaying aliases or selections from an unrelated editor.

pub async fn set_default(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(input): Json<DefaultUpdate>,
) -> Api {
    webagent_models::api::account_catalog::set_default(&app.models_runtime(), identity, input)
        .await
        .map_err(Into::into)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::account_catalog::AccountModelsStoreExt;
    #[tokio::test]
    async fn default_write_is_fenced_and_rejects_forged_sources() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let identity = serde_json::json!({"_user_id":"admin"});
        let Json(saved) = set_default(
            State(app.clone()),
            Extension(identity.clone()),
            Json(DefaultUpdate {
                expected_revision: 0,
                default_entry_id: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(saved["revision"], 1);
        assert!(set_default(
            State(app.clone()),
            Extension(identity.clone()),
            Json(DefaultUpdate {
                expected_revision: 0,
                default_entry_id: None
            })
        )
        .await
        .is_err());
        assert!(set_default(
            State(app.clone()),
            Extension(identity),
            Json(DefaultUpdate {
                expected_revision: 1,
                default_entry_id: Some("platform:forged".into())
            })
        )
        .await
        .is_err());
        assert_eq!(
            app.store
                .account_model_preferences("admin")
                .await
                .unwrap()
                .revision,
            1
        );
        assert!(serde_json::from_value::<DefaultUpdate>(serde_json::json!({
            "expected_revision":1,"default_entry_id":null,"credential_ref":"forged"}))
        .is_err());
    }
}

/// Owner-only: removes a saved model from My Models and from every agent using it.
pub async fn delete_entry(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    axum::extract::Path(entry): axum::extract::Path<String>,
) -> Api {
    webagent_models::api::account_catalog::delete_entry(&app.models_runtime(), identity, entry)
        .await
        .map_err(Into::into)
}

/// Source rehydration and persistence own the security boundary, not a client catalog replay.
pub async fn adopt(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    axum::extract::Path(agent): axum::extract::Path<String>,
    Json(input): Json<crate::account_catalog::Adoption>,
) -> Api {
    webagent_models::api::account_catalog::adopt(&app.models_runtime(), identity, agent, input)
        .await
        .map_err(Into::into)
}

/// `GET /models/me/models`: the caller's own connections and entries (no secrets).
pub async fn own_models(State(app): State<App>, Extension(identity): Extension<Value>) -> Api {
    webagent_models::api::selection::own_models(&app.models_runtime(), identity)
        .await
        .map_err(Into::into)
}
/// `PUT /models/me/models`: save the caller's own rows; no agent is involved.
pub async fn save_own_models(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(input): Json<webagent_models::api::selection::OwnModels>,
) -> Api {
    let clients = super::model_selection_api::names_clients(input.entries.values());
    let owned = crate::harness_bridge::owned_client_ids(&app, &identity, clients).await?;
    webagent_models::api::selection::save_own_models(&app.models_runtime(), identity, input, &owned)
        .await
        .map_err(Into::into)
}
type Id = axum::extract::Path<String>;
/// `POST /models/me/connections/{id}/key`: save the key of one of the caller's connections.
pub async fn connection_key(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    axum::extract::Path(id): Id,
    Json(body): Json<webagent_models::api::selection::ApiKey>,
) -> Api {
    webagent_models::api::selection::connection_key(&app.models_runtime(), identity, id, body)
        .await
        .map_err(Into::into)
}
/// `DELETE /models/me/connections/{id}/key`.
pub async fn connection_key_delete(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    axum::extract::Path(id): Id,
) -> Api {
    webagent_models::api::selection::connection_key_delete(&app.models_runtime(), identity, id)
        .await
        .map_err(Into::into)
}
/// `POST /models/me/connections/{id}/authorization`: start (or show) the device sign-in.
pub async fn connection_authorize(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    axum::extract::Path(id): Id,
) -> Api {
    webagent_models::api::selection::connection_authorize(&app.models_runtime(), identity, id)
        .await
        .map_err(Into::into)
}
/// `POST /models/me/connections/{id}/authorization/reset`.
pub async fn connection_authorization_reset(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    axum::extract::Path(id): Id,
) -> Api {
    webagent_models::api::selection::connection_authorization_reset(
        &app.models_runtime(),
        identity,
        id,
    )
    .await
    .map_err(Into::into)
}
/// `GET /models/me/connections/{id}/discover`: the provider's models, with the saved key.
pub async fn connection_discover(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    axum::extract::Path(id): Id,
) -> Api {
    webagent_models::api::selection::discover(
        &app.models_runtime(),
        identity,
        webagent_models::api::selection::Discovery {
            provider: None,
            api_key: None,
            connection_id: Some(id),
            custom: None,
        },
        &crate::model_discovery::Service,
    )
    .await
    .map_err(Into::into)
}

use webagent_models::api::credentials as vault;
/// `GET /models/me/credentials`: the caller's own saved keys (no key values).
pub async fn own_credentials(State(app): State<App>, Extension(identity): Extension<Value>) -> Api {
    vault::list(&app.models_runtime(), identity, None)
        .await
        .map_err(Into::into)
}
/// `PUT /models/me/credentials`: save a named key in the caller's own vault.
pub async fn own_credential_save(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(body): Json<vault::Save>,
) -> Api {
    vault::save(&app.models_runtime(), identity, None, body)
        .await
        .map_err(Into::into)
}
/// `POST /models/me/credentials/load`: return one saved key to its owner.
pub async fn own_credential_load(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(body): Json<vault::Label>,
) -> Api {
    vault::load(&app.models_runtime(), identity, None, body)
        .await
        .map_err(Into::into)
}
/// `DELETE /models/me/credentials`.
pub async fn own_credential_delete(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(body): Json<vault::Label>,
) -> Api {
    vault::delete(&app.models_runtime(), identity, None, body)
        .await
        .map_err(Into::into)
}
