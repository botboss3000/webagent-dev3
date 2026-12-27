//! The Plan panel's billing routes (Unix server builds only). This release has no connection to
//! the private billing service (docs/billing.md), so they say that billing is not set up.
use axum::{http::StatusCode, routing::get, Extension, Json, Router};
use serde_json::{json, Value};

use crate::App;

/// What the Plan panel may show. People only: no guests, widgets or agent browsers.
async fn summary(Extension(identity): Extension<Value>) -> crate::Api {
    person(&identity)?;
    Ok(Json(
        json!({"configured":false,"connected":false,"offers":[],"summary":null}),
    ))
}

/// A one-time link to the billing provider's hosted page, for the caller only: none without a
/// connection.
async fn link_for(Extension(identity): Extension<Value>) -> crate::Api {
    person(&identity)?;
    Err(crate::ApiError(
        StatusCode::SERVICE_UNAVAILABLE,
        "Billing unavailable".into(),
    ))
}

/// The caller as a person with their own account: no guest, widget or agent browser.
fn person(identity: &Value) -> Result<(), crate::ApiError> {
    let forbidden = || {
        crate::ApiError(
            StatusCode::FORBIDDEN,
            "Billing is for signed-in people".into(),
        )
    };
    if crate::access::identity::CredentialKind::restricted_document(identity)
        || identity["_role"] == "guest"
        || identity["_credential"] == crate::access::identity::TEST_PERSONA
    {
        return Err(forbidden());
    }
    identity["_user_id"]
        .as_str()
        .filter(|user| !user.is_empty())
        .map(|_| ())
        .ok_or_else(forbidden)
}

pub fn router() -> Router<App> {
    Router::new()
        .route("/billing", get(summary))
        .route("/billing/link", axum::routing::post(link_for))
}
