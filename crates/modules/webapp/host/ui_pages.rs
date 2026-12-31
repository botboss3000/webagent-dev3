#[cfg(test)]
use crate::store::StoreRootExt;
use axum::{
    extract::{Path as RoutePath, Request, State},
    http::{header, HeaderMap, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::Value;
use std::path::Path;
use tower::ServiceExt;
#[cfg(test)]
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_accounts_host::AccountsStore;

/// Whether this browser request carries a signed-in administrator's own sign-in. Bearer callers
/// (chat widgets) and sessions the diagnostics (agent) browser signed in with never count.
#[cfg(feature = "administrator")]
pub(crate) async fn administrator_browser(app: &crate::App, headers: &HeaderMap) -> bool {
    if headers.contains_key(header::AUTHORIZATION) {
        return false;
    }
    let Ok(Some(candidate)) = app
        .store
        .accounts_repository()
        .inspect_session(
            webagent_accounts::session_token(headers),
            webagent_host_core::now(),
        )
        .await
    else {
        return false;
    };
    crate::access::Principal::from_account(candidate.account_state())
        .is_ok_and(|principal| principal.active() && principal.administrator())
        && candidate.finish().is_some_and(|session| {
            session.document["user_agent"] != webagent_accounts::DIAGNOSTICS_BROWSER_AGENT
                && !crate::access::identity::CredentialKind::of_sign_in(&session.document)
                    .restricted()
        })
}
/// Builds without the administrator feature serve no administrator pages to anyone.
#[cfg(not(feature = "administrator"))]
pub(crate) async fn administrator_browser(_app: &crate::App, _headers: &HeaderMap) -> bool {
    false
}

pub(super) async fn live_ui(
    State(app): State<crate::App>,
    request: Request,
    next: Next,
) -> Response {
    // Files in `web/admin/` get the missing-file 404 unless the caller is a
    // signed-in administrator; checked first, so the live root is gated too.
    if webagent_webapp::pages::administrator_file(request.uri().path())
        && !administrator_browser(&app, request.headers()).await
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let path = request.uri().path();
    if matches!(path, "/" | "/app" | "/setup.html") || path.starts_with("/web/") {
        // The source checkout's `web/` is served while live UI editing is on.
        if let Some(web) = webagent_webapp::configuration::live_root(
            Path::new(webagent_webapp::configuration::LIVE_SETTINGS),
            &webagent_webapp::pages::checkout_web_root(),
        ) {
            return webagent_webapp::pages::routes(&web)
                .oneshot(request)
                .await
                .expect("infallible UI router");
        }
    }
    next.run(request).await
}
/// Whether a UI file request is answered from the release `web/` folder: live UI
/// editing off and not at the preview address. Only then may a `?v=`-stamped file be cached as
/// immutable, because a preview or a live edit changes a file's bytes without changing its stamp.
pub(super) fn release_files(headers: &HeaderMap) -> bool {
    webagent_webapp::configuration::live_root(
        Path::new(webagent_webapp::configuration::LIVE_SETTINGS),
        &webagent_webapp::pages::checkout_web_root(),
    )
    .is_none()
        && !address::requested(headers)
}
pub async fn catalog(
    State(app): State<crate::App>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, String)> {
    let web = webagent_webapp::configuration::live_root(
        Path::new(webagent_webapp::configuration::LIVE_SETTINGS),
        &webagent_webapp::pages::checkout_web_root(),
    )
    .unwrap_or_else(webagent_webapp::pages::release_web_root);
    catalog_at(&app, &headers, &web).await
}
/// The main page catalog in `web`; administrator pages only for a signed-in administrator.
async fn catalog_at(
    app: &crate::App,
    headers: &HeaderMap,
    web: &Path,
) -> Result<Json<Value>, (StatusCode, String)> {
    let administrator = administrator_browser(app, headers).await;
    let packages = crate::modules::package_ids()
        .into_iter()
        .filter(|id| crate::modules::available(id))
        .filter_map(|id| crate::modules::package_root(&id).map(|root| (id.to_owned(), root)));
    webagent_webapp::pages::catalog(web, administrator, packages)
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
}
pub(crate) async fn module_asset(
    axum::Extension(app): axum::Extension<crate::App>,
    RoutePath((id, name)): RoutePath<(String, String)>,
) -> Response {
    if id == "outbound_notifications" {
        let allowed = app
            .store
            .account_by_id(crate::shared_chat::actor(&app))
            .await
            .ok()
            .flatten()
            .and_then(|account| crate::access::Principal::from_account(&account).ok())
            .is_some_and(|principal| principal.active() && principal.administrator());
        if !allowed {
            return StatusCode::FORBIDDEN.into_response();
        }
    }
    if !crate::modules::available(&id) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(root) = crate::modules::package_root(&id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    webagent_webapp::pages::module_asset(&root, &name).await
}
#[path = "preview_address.rs"]
mod address;
pub(crate) use address::gate as preview_address_gate;
pub(crate) use address::open as page_preview_open;
pub(crate) use address::{look as page_preview_look, stands as page_preview_stands};

#[cfg(test)]
mod administrator_pages_tests {
    use super::*;
    use axum::body::Body;
    use serde_json::json;

    /// Stores a browser session for `user` and returns its cookie header.
    async fn session(app: &crate::App, user: &str, user_agent: &str) -> String {
        let token = uuid::Uuid::new_v4().to_string();
        let generation =
            app.store.account_by_id(user).await.unwrap().unwrap()["generation"].clone();
        app.store
            .put_account_doc(
                &format!("auth:{}", webagent_configuration::digest(&json!(token))),
                &json!({"user_id":user,"csrf":"fixture","expires":webagent_host_core::now()+3600,
                    "generation":generation,"user_agent":user_agent}),
            )
            .await
            .unwrap();
        format!("v3_session={token}")
    }

    /// One `web/` folder with a page catalog, a public page and an administrator page (script and stylesheet).
    fn web_tree() -> tempfile::TempDir {
        let ui = tempfile::tempdir().unwrap();
        for (folder, id) in [
            ("web/pages/wiki", "wiki"),
            ("web/admin/pages/builds", "builds"),
        ] {
            let folder = ui.path().join(folder);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("page.js"), "export function start() {}").unwrap();
            std::fs::write(folder.join("page.css"), "main{}").unwrap();
            std::fs::write(
                folder.join("page.json"),
                format!(r#"{{"id":"{id}","label":"{id}","css":["page.css"],"entry":"page.js"}}"#),
            )
            .unwrap();
        }
        std::fs::create_dir_all(ui.path().join("web")).unwrap();
        std::fs::write(
            ui.path().join("web/page-catalog.json"),
            r#"{"pages":[{"id":"wiki","label":"wiki"},{"id":"builds","label":"builds","admin":true}]}"#,
        )
        .unwrap();
        ui
    }

    /// The status, headers and body a UI file request gets through the administrator gate.
    async fn fetch(
        app: &crate::App,
        web: &Path,
        path: &str,
        headers: &[(&str, &str)],
    ) -> (StatusCode, String, Vec<u8>) {
        let mut request = Request::builder().uri(path);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = webagent_webapp::pages::routes::<crate::App>(web)
            .layer(axum::middleware::from_fn_with_state(app.clone(), live_ui))
            .with_state(app.clone())
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let kind = format!("{:?}", response.headers().get(header::CONTENT_TYPE));
        let body = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap()
            .to_vec();
        (status, kind, body)
    }

    async fn catalog_ids(app: &crate::App, web: &Path, headers: &[(&str, &str)]) -> Vec<String> {
        let mut map = HeaderMap::new();
        for (name, value) in headers {
            map.insert(
                header::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                value.parse().unwrap(),
            );
        }
        let Json(catalog) = catalog_at(app, &map, web).await.unwrap();
        catalog["main"]
            .as_array()
            .unwrap()
            .iter()
            .map(|page| page["id"].as_str().unwrap().to_owned())
            .collect()
    }

    /// Signed out, an ordinary member, a widget bearer, the diagnostics browser and a test
    /// account get the missing-file 404 for administrator files and a catalog without administrator pages.
    #[tokio::test]
    async fn administrator_pages_are_refused_to_everyone_else() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let ui = web_tree();
        let member = app
            .store
            .create_user_account("pages_member", "fixture-only-password-hash")
            .await
            .unwrap();
        let member = member["user_id"].as_str().unwrap().to_owned();
        app.store
            .update_account_access(&member, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        let member_cookie = session(&app, &member, "Fixture browser").await;
        let admin_cookie = session(&app, "admin", "Fixture browser").await;
        let diagnostics_cookie =
            session(&app, "admin", webagent_accounts::DIAGNOSTICS_BROWSER_AGENT).await;
        // The free tier's test account, created at start-up: a member like any other.
        let test_cookie = session(&app, "test_free", "Fixture browser").await;
        let missing = fetch(
            &app,
            &ui.path().join("web"),
            "/web/pages/wiki/missing.js",
            &[],
        )
        .await;
        assert_eq!(missing.0, StatusCode::NOT_FOUND);
        let callers: [&[(&str, &str)]; 6] = [
            &[],
            &[("cookie", &member_cookie)],
            &[("authorization", "Bearer widget-fixture-token")],
            &[
                ("cookie", &admin_cookie),
                ("authorization", "Bearer widget-fixture-token"),
            ],
            &[("cookie", &diagnostics_cookie)],
            &[("cookie", &test_cookie)],
        ];
        for caller in callers {
            for path in [
                "/web/admin/pages/builds/page.js",
                "/web/admin/pages/builds/page.css",
                "/web/%61dmin/pages/builds/page.js",
            ] {
                assert_eq!(
                    fetch(&app, &ui.path().join("web"), path, caller).await,
                    missing,
                    "{path} {caller:?}"
                );
            }
            assert_eq!(
                fetch(
                    &app,
                    &ui.path().join("web"),
                    "/web/pages/wiki/page.js",
                    caller
                )
                .await
                .0,
                StatusCode::OK
            );
            let ids = catalog_ids(&app, &ui.path().join("web"), caller).await;
            assert!(
                ids.contains(&"wiki".into()) && !ids.contains(&"builds".into()),
                "{caller:?}"
            );
        }
    }

    /// A signed-in administrator gets the administrator script, stylesheet and catalog entry.
    #[cfg(feature = "administrator")]
    #[tokio::test]
    async fn administrator_pages_are_served_to_a_signed_in_administrator() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let ui = web_tree();
        let cookie = session(&app, "admin", "Fixture browser").await;
        let caller = [("cookie", cookie.as_str())];
        for (path, body) in [
            (
                "/web/admin/pages/builds/page.js",
                "export function start() {}",
            ),
            ("/web/admin/pages/builds/page.css", "main{}"),
        ] {
            let (status, _, bytes) = fetch(&app, &ui.path().join("web"), path, &caller).await;
            assert_eq!(
                (status, bytes.as_slice()),
                (StatusCode::OK, body.as_bytes()),
                "{path}"
            );
        }
        let ids = catalog_ids(&app, &ui.path().join("web"), &caller).await;
        assert!(ids.contains(&"wiki".into()) && ids.contains(&"builds".into()));
    }
}
