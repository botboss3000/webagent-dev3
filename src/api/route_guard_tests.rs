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
    for line in GUARDED
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
    {
        let (method, pattern) = line.split_once(' ').expect("METHOD PATH");
        let request = Request::builder()
            .method(method)
            .uri(concrete(pattern))
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .expect("request");
        let status = router
            .clone()
            .oneshot(request)
            .await
            .expect("response")
            .status();
        checked += 1;
        if status != StatusCode::UNAUTHORIZED && status != StatusCode::FORBIDDEN {
            open.push(format!("{method} {pattern} -> {status}"));
        }
    }
    assert!(checked > 400, "route guard table too small: {checked}");
    assert!(
        open.is_empty(),
        "routes the table marks signed-in that did not refuse:\n{}",
        open.join("\n")
    );
}

/// Rate-limit rows: every `/api/` request from a client address counts against
/// `request_limits.per_address_per_minute.api`. For a sample of table rows, a fresh address
/// gets exactly the allowed requests (refused for lack of credentials, never 429) and the next
/// one is answered by the limiter with 429 and a retry time.
#[tokio::test]
async fn sampled_routes_answer_from_the_per_address_limiter() {
    use webagent_access_host_storage::AccessRepositoryStore;
    const ALLOWED: u64 = 3;
    let (_root, app) = crate::runtime_tests::fixture().await;
    let mut policy = app.store.read_access_policy().expect("policy");
    policy["request_limits"]["per_address_per_minute"]["api"] = serde_json::json!(ALLOWED);
    app.store
        .write_access_policy(&policy)
        .expect("write policy");
    let router = crate::router(app);
    let rows: Vec<&str> = GUARDED
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .step_by(60)
        .collect();
    assert!(rows.len() >= 6, "too few sampled rows: {}", rows.len());
    for (index, line) in rows.iter().enumerate() {
        let (method, pattern) = line.split_once(' ').expect("METHOD PATH");
        // One address per row (an IPv4 address is its own group), so rows do not share a count.
        let peer: std::net::SocketAddr = format!("198.18.{}.1:40000", index + 1).parse().unwrap();
        // A lane such as the Browser page's has a multiple of the API's cap.
        let allowed = ALLOWED * u64::from(crate::request_limits::address_lane(pattern).1);
        for attempt in 0..=allowed {
            let mut request = Request::builder()
                .method(method)
                .uri(concrete(pattern))
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .expect("request");
            request
                .extensions_mut()
                .insert(axum::extract::ConnectInfo(peer));
            let response = router.clone().oneshot(request).await.expect("response");
            if attempt < allowed {
                assert_ne!(
                    response.status(),
                    StatusCode::TOO_MANY_REQUESTS,
                    "{method} {pattern} limited too early"
                );
            } else {
                assert_eq!(
                    response.status(),
                    StatusCode::TOO_MANY_REQUESTS,
                    "{method} {pattern} not limited"
                );
                assert!(
                    response.headers().contains_key("retry-after"),
                    "{method} {pattern} 429 without retry-after"
                );
            }
        }
    }
}
