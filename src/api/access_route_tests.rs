//! AA1 security proof for the access and accounts handlers moved into `webagent-app-access`.
//! The root keeps mounting them on the same route lines, so the layer order is unchanged:
//! outermost `http_errors`, then `request_limits::per_address`, the body timeout and size limits,
//! `live_preview_layer`, then per route `auth` and (for `/api/v3/admin/*`) `admin_auth`. These tests check
//! it through the real assembled router: every moved administrator route refuses a request
//! without credentials and a signed-in member who is not an administrator, and the public
//! sign-up routes answer without the administrator guard but still count against the per-address
//! request limit.
#[allow(unused_imports)]
use crate::access_test_prelude::*;
use axum::{body::Body, extract::Request, http::StatusCode};
use serde_json::{json, Value};
use tower::ServiceExt;

use super::route_guard_table::GUARDED;

/// Paths of `phase3_api::router()` (nested at `/api/v3/admin/access`) and the registration mode
/// route, as the route table writes them.
const MOVED_ADMIN: &[&str] = &[
    "/api/v3/admin/access/page-policy",
    "/api/v3/admin/access/accounts",
    "/api/v3/admin/access/accounts/{id}",
    "/api/v3/admin/access/client-accounts",
    "/api/v3/admin/access/client-accounts/{id}",
    "/api/v3/admin/access/guest-creations",
    "/api/v3/admin/access/accounts/{id}/catalog-models",
    "/api/v3/admin/access/accounts/{id}/profile",
    "/api/v3/admin/access/accounts/{id}/sessions",
    "/api/v3/admin/access/accounts/{id}/email",
    "/api/v3/admin/access/accounts/{id}/password-reset",
    "/api/v3/admin/access/accounts/{id}/second-factors",
    "/api/v3/admin/access/accounts/{id}/sessions/{session_id}",
    "/api/v3/admin/access/tiers",
    "/api/v3/admin/access/tiers/order",
    "/api/v3/admin/access/tiers/{id}",
    "/api/v3/admin/access/agents/{id}/tool-callers",
    "/api/v3/admin/access/memberships/{user_id}/{agent_id}",
    "/api/v3/admin/access/agents/{id}/tool-permissions",
    "/api/v3/admin/access/agents/{id}/ability-permissions",
    "/api/v3/admin/access/audit",
    "/api/v3/admin/access/registration",
];

fn concrete(pattern: &str) -> String {
    pattern
        .split('/')
        .map(|s| {
            if s.starts_with('{') && s.ends_with('}') {
                "fixture"
            } else {
                s
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// A signed-in ordinary member (not an administrator): cookie token and CSRF token.
async fn member(app: &crate::App) -> (String, String) {
    let account = app
        .store
        .create_user_account("aa1member", "fixture-only-password-hash")
        .await
        .unwrap();
    let id = account["user_id"].as_str().unwrap().to_owned();
    app.store
        .update_account_access(
            &id,
            1,
            crate::access::AccountStatus::Active,
            app.store.full_user_tier().await,
        )
        .await
        .unwrap();
    let generation = app.store.account_by_id(&id).await.unwrap().unwrap()["generation"].clone();
    let (token, csrf) = (crate::runtime_tests::new_cookie(), crate::uuid());
    app.store
        .put_account_doc(
            &format!("auth:{}", crate::digest(&json!(token))),
            &json!({"user_id":id,"generation":generation,"csrf":csrf,"expires":crate::now()+3600}),
        )
        .await
        .unwrap();
    (token, csrf)
}

fn request(method: &str, path: &str, caller: Option<&(String, String)>) -> Request {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some((token, csrf)) = caller {
        builder = builder
            .header("cookie", format!("v3_session={token}"))
            .header("x-csrf-token", csrf);
    }
    builder.body(Body::from("{}")).unwrap()
}

#[tokio::test]
async fn moved_admin_routes_refuse_anonymous_callers_and_members() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    let caller = member(&app).await;
    let router = crate::router(app);
    let rows: Vec<(&str, &str)> = GUARDED
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once(' '))
        .filter(|(_, path)| MOVED_ADMIN.contains(path))
        .collect();
    // Every listed path is in the guard table, with at least one method each.
    for path in MOVED_ADMIN {
        assert!(
            rows.iter().any(|(_, p)| p == path),
            "{path} missing from the guard table"
        );
    }
    let mut open = Vec::new();
    for (method, pattern) in &rows {
        let path = concrete(pattern);
        let anonymous = router
            .clone()
            .oneshot(request(method, &path, None))
            .await
            .unwrap()
            .status();
        if anonymous != StatusCode::UNAUTHORIZED && anonymous != StatusCode::FORBIDDEN {
            open.push(format!("anonymous {method} {pattern} -> {anonymous}"));
        }
        let signed_in = router
            .clone()
            .oneshot(request(method, &path, Some(&caller)))
            .await
            .unwrap()
            .status();
        if signed_in != StatusCode::UNAUTHORIZED && signed_in != StatusCode::FORBIDDEN {
            open.push(format!("member {method} {pattern} -> {signed_in}"));
        }
    }
    assert!(
        rows.len() >= MOVED_ADMIN.len(),
        "too few rows: {}",
        rows.len()
    );
    assert!(
        open.is_empty(),
        "moved admin routes that did not refuse:\n{}",
        open.join("\n")
    );
}

#[tokio::test]
async fn public_sign_up_routes_skip_the_admin_guard_but_not_the_request_limit() {
    const ALLOWED: u64 = 3;
    let (_root, app) = crate::runtime_tests::fixture().await;
    let mut policy = app.store.read_access_policy().expect("policy");
    policy["request_limits"]["per_address_per_minute"]["api"] = json!(ALLOWED);
    app.store
        .write_access_policy(&policy)
        .expect("write policy");
    let router = crate::router(app);
    // The access mode answers without credentials (outside `auth` and `admin_auth`).
    let open: Value = {
        let response = router
            .clone()
            .oneshot(request("GET", "/api/v3/auth/access-mode", None))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "access mode is public");
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 16)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    assert!(!open.is_null(), "access mode answered with a body");
    for (index, (method, path)) in [
        ("POST", "/api/v3/auth/register"),
        ("POST", "/api/v3/auth/guest-login"),
        ("POST", "/api/v3/chat-invitations/preview"),
        ("GET", "/api/v3/auth/access-mode"),
    ]
    .into_iter()
    .enumerate()
    {
        let peer: std::net::SocketAddr = format!("198.19.{}.1:40000", index + 1).parse().unwrap();
        for attempt in 0..=ALLOWED {
            let mut request = request(method, path, None);
            request
                .extensions_mut()
                .insert(axum::extract::ConnectInfo(peer));
            let status = router.clone().oneshot(request).await.unwrap().status();
            if attempt < ALLOWED {
                assert_ne!(
                    status,
                    StatusCode::TOO_MANY_REQUESTS,
                    "{method} {path} limited early"
                );
                assert_ne!(
                    status,
                    StatusCode::UNAUTHORIZED,
                    "{method} {path} behind a sign-in guard"
                );
            } else {
                assert_eq!(
                    status,
                    StatusCode::TOO_MANY_REQUESTS,
                    "{method} {path} not limited"
                );
            }
        }
    }
}
