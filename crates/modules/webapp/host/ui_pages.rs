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
use webagent_webapp::live_preview;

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

pub(super) async fn live_preview_layer(
    State(app): State<crate::App>,
    mut request: Request,
    next: Next,
) -> Response {
    // Files in `web/admin/` get the missing-file 404 unless the caller is a
    // signed-in administrator; checked first, so a preview's files are gated too.
    if webagent_webapp::pages::administrator_file(request.uri().path())
        && !administrator_browser(&app, request.headers()).await
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let path = request.uri().path();
    let page = path == "/app" || webagent_webapp::pages::agent_page(path);
    let settings = path.starts_with("/config/web/");
    if !(page || settings || path.starts_with("/web/"))
        || path.starts_with(live_preview::BAR_FOLDER)
    {
        return next.run(request).await;
    }
    let Some(preview) = preview(&app, request.headers()).await else {
        return next.run(request).await;
    };
    let copy = match preview.copy(page).await {
        Some(copy) => copy,
        // An agent must not take the release for its task's pages.
        None if preview.seen.own => return (
            StatusCode::SERVICE_UNAVAILABLE,
            "The preview of this task is still being made. Load the page again in a few seconds.",
        )
            .into_response(),
        None => {
            let mut response = next.run(request).await;
            response.extensions_mut().insert(Previewed);
            return if page {
                barred(response).await
            } else {
                response
            };
        }
    };
    // Nothing the browser kept from the release may stand in for the copy's file.
    for asked in [header::IF_MODIFIED_SINCE, header::IF_NONE_MATCH] {
        request.headers_mut().remove(asked);
    }
    let mut response = if settings {
        live_preview::with_settings(copy, next.run(request)).await
    } else {
        webagent_webapp::pages::routes(&copy.join("web"))
            .oneshot(request)
            .await
            .expect("infallible UI router")
    };
    response.extensions_mut().insert(Previewed);
    if page {
        barred(response).await
    } else {
        response
    }
}

/// Marks a response a live preview answered: the browser never keeps it.
#[derive(Clone)]
pub(super) struct Previewed;

/// The live preview one browser sees, read once per request.
pub(crate) struct Preview {
    folder: std::path::PathBuf,
    state: live_preview::State,
    seen: live_preview::Seen,
}

impl Preview {
    /// The merged copy to serve. A new view's first copy takes some seconds; a page waits for it.
    async fn copy(&self, wait: bool) -> Option<std::path::PathBuf> {
        let found = self.state.copy(&self.folder, &self.seen);
        if found.is_some() || !wait {
            return found;
        }
        for _ in 0..COPY_WAITS {
            tokio::time::sleep(COPY_WAIT).await;
            let found = live_preview::state(&self.folder).copy(&self.folder, &self.seen);
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// What the page's bar shows ([`live_preview::State::bar`]).
    pub(crate) fn bar(&self, asleep: bool) -> Value {
        self.state
            .bar(&self.seen, webagent_host_core::now(), asleep)
    }
}
const COPY_WAIT: std::time::Duration = std::time::Duration::from_millis(500);
const COPY_WAITS: u32 = 16;

#[cfg(test)]
thread_local! {
    /// The live preview folder of the current test instead of the broker's.
    static PREVIEW_FOLDER: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// The live preview of this request's browser, or `None` for everybody who gets the release: all
/// but administrators, and administrators who did not switch it on. A one-task view belongs to
/// one browser sign-in and is the only view a browser an agent drives can have.
#[cfg(feature = "administrator")]
pub(crate) async fn preview(app: &crate::App, headers: &HeaderMap) -> Option<Preview> {
    let folder = live_preview::folder();
    #[cfg(test)]
    let folder = PREVIEW_FOLDER.with_borrow(|set| set.clone()).or(folder);
    let folder = folder?;
    let state = live_preview::state(&folder);
    let token = webagent_accounts::session_token(headers);
    if state.idle() || token.is_empty() || headers.contains_key(header::AUTHORIZATION) {
        return None;
    }
    let now = webagent_host_core::now();
    let account = app
        .store
        .accounts_repository()
        .inspect_session(token, now)
        .await
        .ok()??;
    let principal = crate::access::Principal::from_account(account.account_state()).ok()?;
    if !principal.active() || !principal.administrator() {
        return None;
    }
    let document = account.finish()?.document;
    let user = document["user_id"].as_str()?.to_owned();
    let draft = crate::access::identity::CredentialKind::of_sign_in(&document)
        == crate::access::identity::CredentialKind::DraftBrowser;
    let seen = match state.own_view(&live_preview::session_mark(token), now) {
        Some(own) => own,
        // A browser checking a draft whose view has ended shows the release, never the
        // administrator's own combination.
        None if !draft && administrator_browser(app, headers).await => {
            state.combined_view(&user)?
        }
        None => return None,
    };
    Some(Preview {
        folder,
        state,
        seen,
    })
}
#[cfg(not(feature = "administrator"))]
pub(crate) async fn preview(_app: &crate::App, _headers: &HeaderMap) -> Option<Preview> {
    None
}

/// The app page with the preview's bar.
async fn barred(response: Response) -> Response {
    let (mut parts, body) = response.into_parts();
    let Ok(body) = axum::body::to_bytes(body, 4 * 1024 * 1024).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    parts.headers.remove(header::CONTENT_LENGTH);
    let html = live_preview::with_bar(&String::from_utf8_lossy(&body));
    Response::from_parts(parts, html.into())
}

/// Whether a UI file request may be answered from the release `web/` folder: not at the preview
/// address. Only then, and when no live preview answered it ([`Previewed`]), may a file with a
/// stamp of the release be cached as immutable.
pub(super) fn release_files(headers: &HeaderMap) -> bool {
    !address::requested(headers)
}
pub async fn catalog(
    State(app): State<crate::App>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, String)> {
    let copy = match preview(&app, &headers).await {
        Some(preview) => preview.copy(false).await,
        None => None,
    };
    let web = copy.map_or_else(webagent_webapp::pages::release_web_root, |copy| {
        copy.join("web")
    });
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
        let token = crate::runtime_tests::new_cookie();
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
            .layer(axum::middleware::from_fn_with_state(
                app.clone(),
                live_preview_layer,
            ))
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

    /// The broker's folder: `admin` has the preview on, and `sign_in` opened one task's view.
    fn preview_tree(sign_in: &str) -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        for (view, word) in [("admin-a", "merged"), ("task-t", "one task")] {
            let web = folder.path().join("views").join(view).join("b1/web");
            std::fs::create_dir_all(web.join("live-preview")).unwrap();
            std::fs::write(web.join("a.js"), word).unwrap();
            std::fs::write(web.join("live-preview/bar.js"), "broken edit").unwrap();
            std::fs::write(
                web.join("index.html"),
                format!("<head></head><body>{word}</body>"),
            )
            .unwrap();
        }
        let mark = live_preview::session_mark(sign_in);
        let state = json!({"checked_at":webagent_host_core::now(),"admins":{"admin":"admin-a"},
            "sessions":{mark:{"view":"task-t","until":webagent_host_core::now()+60}},
            "views":{"admin-a":{"build":"b1"},"task-t":{"build":"b1"}}});
        std::fs::write(folder.path().join("state.json"), state.to_string()).unwrap();
        folder
    }

    /// Only the administrator who switched it on gets the merged copy, an agent's browser only the
    /// task view opened for its own sign-in, and the bar always comes from the release.
    #[cfg(feature = "administrator")]
    #[tokio::test]
    async fn a_live_preview_is_served_only_to_the_browser_it_is_for() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let ui = web_tree();
        let web = ui.path().join("web");
        std::fs::create_dir_all(web.join("live-preview")).unwrap();
        std::fs::write(web.join("live-preview/bar.js"), "release bar").unwrap();
        std::fs::write(web.join("a.js"), "release").unwrap();
        std::fs::write(web.join("index.html"), "<head></head><body>release</body>").unwrap();
        let admin = session(&app, "admin", "Fixture browser").await;
        let agent = session(&app, "admin", webagent_accounts::DIAGNOSTICS_BROWSER_AGENT).await;
        let viewer = session(&app, "admin", webagent_accounts::DIAGNOSTICS_BROWSER_AGENT).await;
        let member = session(&app, "test_free", "Fixture browser").await;
        let folder = preview_tree(viewer.strip_prefix("v3_session=").unwrap());
        PREVIEW_FOLDER.set(Some(folder.path().to_path_buf()));
        // A draft check without a view of its own shows the release, not the administrator's copy.
        let repository = app.store.accounts_repository();
        let account = app.store.account_by_id("admin").await.unwrap().unwrap();
        let checking = repository
            .issue_draft_browser_session(
                "admin",
                account["generation"].as_str().unwrap(),
                webagent_host_core::now(),
                600,
                webagent_accounts::AgentBrowserBinding {
                    agent_id: "shared_default",
                    allowed_session_ids: &[],
                },
                "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee",
            )
            .await
            .unwrap();
        let checking = format!("v3_session={}", checking.token);
        for (cookie, file, page) in [
            (Some(&admin), "merged", "merged"),
            (Some(&viewer), "one task", "one task"),
            (Some(&agent), "release", "release"),
            (Some(&checking), "release", "release"),
            (Some(&member), "release", "release"),
            (None, "release", "release"),
        ] {
            let headers: Vec<_> = cookie.map(|c| ("cookie", c.as_str())).into_iter().collect();
            let got = |path: &'static str| fetch(&app, &web, path, &headers);
            assert_eq!(got("/web/a.js?v=1").await.2, file.as_bytes(), "{page}");
            assert_eq!(got("/web/live-preview/bar.js").await.2, b"release bar");
            for address in ["/app", "/agent/helper", "/agent/helper/chat/s-1"] {
                let html = String::from_utf8(got(address).await.2).unwrap();
                assert!(html.contains(page), "{address}: {html}");
                assert_eq!(html.contains("/web/live-preview/bar.js"), page != "release");
            }
        }
        // The browser keeps nothing of a preview, however the address is stamped.
        let asked = Request::builder()
            .uri("/web/a.js?v=0123456789ab")
            .header("cookie", &admin)
            .body(Body::empty())
            .unwrap();
        let answer = crate::router(app.clone()).oneshot(asked).await.unwrap();
        assert_eq!(answer.status(), StatusCode::OK);
        assert_eq!(answer.headers()[header::CACHE_CONTROL], "no-store");
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, admin.parse().unwrap());
        assert_eq!(
            preview(&app, &headers).await.unwrap().bar(false)["own"],
            false
        );
        headers.insert(header::AUTHORIZATION, "Bearer widget".parse().unwrap());
        assert!(preview(&app, &headers).await.is_none());
        PREVIEW_FOLDER.set(None);
    }
}
