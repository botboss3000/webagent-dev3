//! "Continue as visitor" over HTTP: nobody is signed in, so only the app's own page may send it.
use super::*;

async fn press(app: &App, origin: Option<&str>) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method("POST")
        .uri("/api/v3/oauth/consent/visitor")
        .header("host", "dev.test")
        .header("content-type", "application/json");
    if let Some(origin) = origin {
        request = request.header("origin", origin);
    }
    let body = Body::from(json!({"request":"none"}).to_string());
    let request = request.body(body).unwrap();
    let response = router(app.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[tokio::test]
async fn only_the_apps_own_page_may_continue_as_a_visitor() {
    let (_root, app) = fixture().await;
    for origin in [None, Some("https://elsewhere.test"), Some("null")] {
        let (status, body) = press(&app, origin).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{origin:?}");
        assert_eq!(body["error"], "Invalid request origin");
    }
    // The page's own press gets past that, and no sign-in is asked for. Outside agents are off.
    let (status, _) = press(&app, Some("https://dev.test")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
