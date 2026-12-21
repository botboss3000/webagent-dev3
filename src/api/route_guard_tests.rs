//! Route guard cross-check: every route the route table marks as signed-in only (its middleware
//! stack holds `auth`, `admin_auth` or `message_api_auth`) refuses a request without credentials,
//! through the real assembled router. The table is generated from source by
//! `route_table.py` + `route_guard_list.py` (control project) and regenerated with each release
//! that moves routes, so a route that lost its guard shows up here as well as in the table diff.
use axum::{body::Body, extract::Request, http::StatusCode};
use tower::ServiceExt;

use super::route_guard_table::GUARDED;

/// A concrete path for a route pattern: every `{param}` and `{*rest}` becomes a plain segment.
fn concrete(pattern: &str) -> String {
    pattern
        .split('/')
        .map(|segment| {
            if segment.starts_with('{') && segment.ends_with('}') {
                "fixture"
            } else {
                segment
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

#[tokio::test]
async fn every_signed_in_route_refuses_a_request_without_credentials() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    let router = crate::router(app);
    let mut checked = 0;
    let mut open = Vec::new();
    for line in GUARDED.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')) {
        let (method, pattern) = line.split_once(' ').expect("METHOD PATH");
        let request = Request::builder()
            .method(method)
            .uri(concrete(pattern))
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .expect("request");
        let status = router.clone().oneshot(request).await.expect("response").status();
        checked += 1;
        if status != StatusCode::UNAUTHORIZED && status != StatusCode::FORBIDDEN {
            open.push(format!("{method} {pattern} -> {status}"));
        }
    }
    assert!(checked > 400, "route guard table too small: {checked}");
    assert!(open.is_empty(), "routes the table marks signed-in that did not refuse:\n{}", open.join("\n"));
}
