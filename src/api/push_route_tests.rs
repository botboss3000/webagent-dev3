//! Push notification routes through the real assembled router (docs/push-notifications.md).
//! With the shipped setting `off`, a signed-in person is told notifications are not available
//! and the other signed-in routes refuse; the stop route answers without a sign-in, refuses a
//! push address outside the fixed services, and silences only what it is given.
use crate::store::StoreRootExt;
use axum::{body::Body, extract::Request, http::StatusCode};
use serde_json::{json, Value};
use tower::ServiceExt;

async fn answer(app: &crate::App, request: Request) -> (StatusCode, Value) {
    let response = crate::router(app.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

fn post(path: &str, cookie: Option<(&str, &str)>, body: Value) -> Request {
    let mut builder = Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/json");
    if let Some((token, csrf)) = cookie {
        builder = builder
            .header("cookie", format!("v3_session={token}"))
            .header("x-csrf-token", csrf);
    }
    builder.body(Body::from(body.to_string())).unwrap()
}

#[tokio::test]
async fn push_starts_off_and_the_stop_route_needs_no_sign_in() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    let (token, csrf) = (crate::runtime_tests::new_cookie(), "push-fixture");
    app.store
        .put_account_doc(
            &format!("auth:{}", crate::digest(&json!(token))),
            &json!({"csrf":csrf,"expires":crate::now()+3600,"generation":"fixture-generation"}),
        )
        .await
        .unwrap();
    let get = Request::builder()
        .uri("/api/v3/push")
        .header("cookie", format!("v3_session={token}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        answer(&app, get).await,
        (StatusCode::OK, json!({"available": false}))
    );
    let (status, body) = answer(
        &app,
        post("/api/v3/push/devices", Some((&token, csrf)), json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "Notifications are not available");
    let endpoint = "https://fcm.googleapis.com/fcm/send/unknown-device";
    assert_eq!(
        answer(
            &app,
            post("/api/v3/push/stop", None, json!({"endpoint": endpoint}))
        )
        .await,
        (StatusCode::OK, json!({"on": false}))
    );
    let (status, _) = answer(
        &app,
        post(
            "/api/v3/push/stop",
            None,
            json!({"endpoint": "https://example.com/push"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = answer(
        &app,
        post(
            "/api/v3/push/stop",
            None,
            json!({"endpoint": endpoint, "reason": "anything"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
