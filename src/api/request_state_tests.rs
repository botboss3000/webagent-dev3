//! The request extractor moved to `webagent_app_state` keeps its per-request behaviour: one catalog
//! pinned per request (and reused within it) and the API's engine component adoption recorded.
//! (The catalog adoption record needs a published release root, which tests do not configure.)
use axum::extract::FromRequestParts;
use std::sync::Arc;

#[tokio::test]
async fn the_extractor_pins_one_catalog_per_request_and_records_adoption() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    let adoption = app.store.root.join("publication/engine-api.json");
    let _ = std::fs::remove_file(&adoption);
    let (mut parts, _) = axum::http::Request::new(()).into_parts();
    let webagent_app_state::State(first) =
        webagent_app_state::State::<crate::App>::from_request_parts(&mut parts, &app)
            .await
            .expect("extract");
    let pinned = parts
        .extensions
        .get::<Arc<webagent_native_catalog::abilities::Catalog>>()
        .cloned()
        .expect("the request carries its pinned catalog");
    assert!(Arc::ptr_eq(&first.abilities, &pinned));
    let webagent_app_state::State(second) =
        webagent_app_state::State::<crate::App>::from_request_parts(&mut parts, &app)
            .await
            .expect("extract again");
    assert!(
        Arc::ptr_eq(&second.abilities, &pinned),
        "a request keeps the catalog it pinned"
    );
    assert!(
        adoption.is_file(),
        "engine component adoption recorded for the API"
    );
}
