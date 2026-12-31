use axum::{
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tower::ServiceExt;
use tower_http::services::{ServeDir, ServeFile};

#[derive(Deserialize)]
struct Descriptor {
    id: String,
    label: String,
    #[serde(default)]
    order: i64,
    html: Option<String>,
    css: Option<Vec<String>>,
    entry: Option<String>,
}

fn asset(folder: &Path, base: &str, name: &str) -> Result<String, String> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        || !folder.join(name).is_file()
        || folder.join(name).is_symlink()
    {
        return Err(format!("Invalid page asset: {base}/{name}"));
    }
    Ok(format!("{base}/{name}"))
}

/// The worker of the browser on an agent's Browser page (docs/browser-page.md).
const BROWSER_WORKER: &str = "/web/pages/agent/browser/worker.js";

/// The `content-security-policy` of a file. A worker has the policy of its own file, so only the
/// browser's worker may start WebAssembly, and it may reach nothing but this app.
#[must_use]
pub fn content_policy(path: &str) -> &'static str {
    if path == BROWSER_WORKER {
        "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'"
    } else {
        "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' data: blob:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'"
    }
}

/// The folder under `web/` whose files only signed-in administrators get.
pub const WEB_ADMINISTRATOR_FOLDER: &str = "admin";

/// Where the released app keeps its UI: `V3_UI_ROOT`, else `ui` in the app root. Only its
/// parent folder matters, because `web/` is its sibling; the `ui` folder itself need not exist.
fn release_ui_root() -> PathBuf {
    std::env::var_os("V3_UI_ROOT").map_or_else(
        || webagent_configuration::paths::app().join("ui"),
        PathBuf::from,
    )
}

/// The released `web/` folder: `V3_WEB_ROOT`, else beside the released UI root, so an
/// installation that sets only `V3_UI_ROOT` keeps working. The path is only computed, so
/// `web/` serves with no `ui` folder on disk.
pub fn release_web_root() -> PathBuf {
    std::env::var_os("V3_WEB_ROOT")
        .map_or_else(|| release_ui_root().with_file_name("web"), PathBuf::from)
}

/// The released `tools/` folder: downloadable tools the app serves from routes (the harness
/// bridge client), beside the released `web/`.
pub fn release_tools_root() -> PathBuf {
    release_web_root().with_file_name("tools")
}

/// The source checkout's own `web/` folder, served while live UI editing is on.
pub fn checkout_web_root() -> PathBuf {
    webagent_configuration::paths::checkout().join("web")
}

/// An HTML page under `web/`, from the checkout while live UI editing is on, else the release.
pub async fn web_page(path: &str) -> std::io::Result<String> {
    let live = checkout_web_root().join(path);
    let editing =
        crate::configuration::app_settings(Path::new(crate::configuration::LIVE_SETTINGS))
            .is_ok_and(|s| s["development"]["live_ui_editing"] == true);
    let file = if editing && live.is_file() {
        live
    } else {
        release_web_root().join(path)
    };
    tokio::fs::read_to_string(file).await
}

/// Decodes `%XX` escapes as the file server does; malformed escapes stay as written.
fn percent_decoded(path: &str) -> Vec<u8> {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (bytes[i], bytes.get(i + 1), bytes.get(i + 2)) {
            (b'%', Some(&hi), Some(&lo)) if hex(hi).is_some() && hex(lo).is_some() => {
                out.push((hex(hi).unwrap() * 16 + hex(lo).unwrap()) as u8);
                i += 3;
            }
            (b, _, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    out
}

/// Whether a request path names something in the administrator folder `web/admin/`, read the
/// way the `/web` file server resolves it (escapes decoded, empty and `.` segments skipped). A
/// `..` segment counts as inside, failing closed; the file server refuses those paths anyway.
pub fn administrator_file(path: &str) -> bool {
    // Only the `/web` tree serves files; the router matches that prefix undecoded.
    if !path.starts_with("/web") {
        return false;
    }
    let decoded = percent_decoded(path);
    let mut segments = decoded
        .split(|&b| b == b'/')
        .filter(|segment| !segment.is_empty() && *segment != b".");
    let folder: &[&[u8]] = match segments.next() {
        Some(b"web") => &[WEB_ADMINISTRATOR_FOLDER.as_bytes()],
        _ => return false,
    };
    let rest: Vec<&[u8]> = segments.collect();
    rest.contains(&b"..".as_slice())
        || (rest.len() >= folder.len()
            && rest
                .iter()
                .zip(folder)
                .all(|(part, name)| part.eq_ignore_ascii_case(name)))
}

/// The page list file in `web/`: every main page, administrator pages flagged `"admin": true`.
pub const PAGE_CATALOG: &str = "page-catalog.json";

#[derive(Deserialize)]
struct CatalogEntry {
    id: String,
    label: String,
    #[serde(default)]
    order: i64,
    #[serde(default)]
    admin: bool,
}

#[derive(Deserialize)]
struct CatalogFile {
    pages: Vec<CatalogEntry>,
}

/// The main pages listed in `web/page-catalog.json`, plus the administrator ones when
/// `administrator` is true; administrator pages carry `"admin": true`.
pub fn discover(web: &Path, administrator: bool) -> Result<Value, String> {
    let file = web.join(PAGE_CATALOG);
    let text = fs::read_to_string(&file).map_err(|e| format!("Cannot read page catalog: {e}"))?;
    let listed: CatalogFile =
        serde_json::from_str(&text).map_err(|e| format!("Invalid {}: {e}", file.display()))?;
    let mut pages: Vec<Value> = Vec::new();
    for page in listed.pages {
        if page.label.trim().is_empty()
            || page.id.is_empty()
            || !page
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return Err(format!(
                "Invalid page identity in {PAGE_CATALOG}: {}",
                page.id
            ));
        }
        if pages.iter().any(|known| known["id"] == page.id.as_str()) {
            return Err(format!("Duplicate page id in {PAGE_CATALOG}: {}", page.id));
        }
        pages.push(json!({"id":page.id,"label":page.label,"order":page.order,
            "html":null,"css":[],"entry":null,"admin":page.admin}));
    }
    if !administrator {
        pages.retain(|page| page["admin"] == false);
    }
    pages.sort_by(|a, b| {
        a["order"]
            .as_i64()
            .cmp(&b["order"].as_i64())
            .then_with(|| a["label"].as_str().cmp(&b["label"].as_str()))
    });
    Ok(json!({"main":pages}))
}

/// Absolute origin for canonical/Open Graph URLs; never taken from the request Host header.
pub fn public_origin() -> String {
    webagent_configuration::brand::public_origin()
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Search and social-preview tags for a public page. `description` is that page's sentence and
/// `site_description` the landing page's, used for the site-wide structured data; either may be
/// absent (`search` in the app settings), which leaves its tags out. Scrapers reject relative
/// image/page URLs.
pub fn seo_head(origin: &str, description: Option<&str>, site_description: Option<&str>) -> String {
    let home = format!("{origin}/");
    let app = webagent_configuration::brand::name();
    let mut organization = json!({"@context": "https://schema.org", "@type": "Organization",
        "name": app, "url": home, "logo": format!("{origin}/web/app-icon.svg"),
        "sameAs": [webagent_configuration::brand::source()]});
    if let Some(site_description) = site_description {
        organization["description"] = json!(site_description);
    }
    let website = json!({"@context": "https://schema.org", "@type": "WebSite", "name": app,
        "url": home});
    let structured = json!([organization, website])
        .to_string()
        .replace("</", "<\\/");
    let (home, image) = (escape(&home), escape(&format!("{origin}/web/og-card.png")));
    let tag = |template: &str| {
        description.map_or_else(String::new, |d| template.replace("{}", &escape(d)) + "\n")
    };
    format!(
        r#"{}<link rel="canonical" href="{home}">
<meta property="og:type" content="website">
<meta property="og:site_name" content="{app}">
<meta property="og:title" content="{app}">
{}<meta property="og:url" content="{home}">
<meta property="og:image" content="{image}">
<meta property="og:image:width" content="1200">
<meta property="og:image:height" content="630">
<meta property="og:image:alt" content="{app}">
<meta property="og:locale" content="en_US">
<meta name="twitter:card" content="summary_large_image">
<meta name="twitter:title" content="{app}">
{}<meta name="twitter:image" content="{image}">
<script type="application/ld+json">{structured}</script>"#,
        tag(r#"<meta name="description" content="{}">"#),
        tag(r#"<meta property="og:description" content="{}">"#),
        tag(r#"<meta name="twitter:description" content="{}">"#),
    )
}

/// `page`'s search description and the landing page's, read from the live app settings on
/// every request so an edit applies at the next page load. An unreadable or invalid file
/// leaves them out rather than failing the page.
fn search_descriptions(page: &str) -> (Option<String>, Option<String>) {
    let settings =
        crate::configuration::app_settings(Path::new(crate::configuration::LIVE_SETTINGS))
            .unwrap_or_default();
    let read = |page| {
        crate::configuration::search_description(&settings, page)
            .ok()
            .flatten()
    };
    (read(page), read("landing"))
}

pub fn robots(origin: &str) -> String {
    format!("User-agent: *\nDisallow: /api/\nDisallow: /embed/\nDisallow: /health/\nDisallow: /a/\nDisallow: /oauth/\nDisallow: /setup.html\n\nSitemap: {origin}/sitemap.xml\n")
}

pub fn sitemap(origin: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n  <url><loc>{0}/</loc></url>\n  <url><loc>{0}/wiki</loc></url>\n</urlset>\n",
        escape(origin)
    )
}

/// Serves the landing page (`/`) or app shell (`/app`) with the shared tags; both
/// canonicalize to `/` so search engines index the landing page. `page` names its search
/// description in the app settings (`landing` or `app`).
async fn app_shell(index: PathBuf, page: &'static str) -> Response {
    match tokio::fs::read_to_string(index).await {
        Ok(html) => {
            let (description, site_description) = search_descriptions(page);
            let head = seo_head(
                &public_origin(),
                description.as_deref(),
                site_description.as_deref(),
            );
            (
                [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                html.replacen("</title>", &format!("</title>\n{head}"), 1),
            )
                .into_response()
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

pub fn routes<S: Clone + Send + Sync + 'static>(web: &Path) -> Router<S> {
    // `/app`, the landing page at `/` and the setup page are all files in `web/`.
    let (index, landing) = (web.join("index.html"), web.join("landing/landing.html"));
    Router::new()
        .route("/app", get(move || app_shell(index.clone(), "app")))
        .route("/", get(move || app_shell(landing.clone(), "landing")))
        .route(
            "/robots.txt",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
                    robots(&public_origin()),
                )
            }),
        )
        .route(
            "/sitemap.xml",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/xml")],
                    sitemap(&public_origin()),
                )
            }),
        )
        // Where browsers and other apps look for a site's picture on their own.
        .route_service(
            "/favicon.ico",
            ServeFile::new(web.join("shared-assets/brand/icon-192.png")),
        )
        .route_service("/setup.html", ServeFile::new(web.join("setup/setup.html")))
        .route("/config/ui/{*path}", get(config_ui))
        .route("/config/web/{*path}", get(config_web))
        // The new shell is served only at `/app`: its file is not a second address for it.
        .route("/web/index.html", get(|| async { StatusCode::NOT_FOUND }))
        .nest_service("/web", web_files(web))
}

/// UI settings files live in `config/ui/` (read live, checkout first), served at
/// `/config/ui/<path>`.
pub fn ui_config(path: &str) -> Option<Vec<u8>> {
    let relative = path.trim_start_matches('/');
    if !relative.ends_with(".json") {
        return None;
    }
    webagent_configuration::live::read(
        &format!("config/ui/{relative}"),
        4 * 1024 * 1024,
        |_| Ok(()),
    )
    .ok()
}

async fn config_ui(axum::extract::Path(path): axum::extract::Path<String>) -> Response {
    match ui_config(&path) {
        Some(bytes) => (
            [
                (header::CONTENT_TYPE, "application/json"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            bytes,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The new UI's settings live in `config/web/` (read live, checkout first), served at
/// `/config/web/<path>` so the replacement shell owns its configuration separately from
/// the `config/ui/` files the current app reads.
pub fn web_config(path: &str) -> Option<Vec<u8>> {
    let relative = path.trim_start_matches('/');
    if !relative.ends_with(".json") {
        return None;
    }
    let file = format!("config/web/{relative}");
    webagent_configuration::live::read(&file, 4 * 1024 * 1024, |_| Ok(())).ok()
}

async fn config_web(axum::extract::Path(path): axum::extract::Path<String>) -> Response {
    match web_config(&path) {
        Some(bytes) => (
            [
                (header::CONTENT_TYPE, "application/json"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            bytes,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Drops `Accept-Encoding` so a missing file whose name minus its extension is a folder is a 404.
/// tower-http 0.6 ServeDir retries a missing `x.js` as `x` under `Accept-Encoding: identity` and
/// opens folder `x` (200, empty body); the UI ships no precompressed variants to negotiate.
fn without_accept_encoding(mut request: axum::extract::Request) -> axum::extract::Request {
    request.headers_mut().remove(header::ACCEPT_ENCODING);
    request
}

type Strip = fn(axum::extract::Request) -> axum::extract::Request;

/// `web/` files without the folder-to-`index.html` fallback, so `/web/` is not the shell either.
fn web_files(web: &Path) -> tower::util::MapRequest<ServeDir, Strip> {
    ServeDir::new(web)
        .append_index_html_on_directories(false)
        .map_request(without_accept_encoding as Strip)
}

/// Package availability is supplied by Extensions; Webapp validates descriptors and assets.
pub fn catalog(
    web: &Path,
    administrator: bool,
    packages: impl IntoIterator<Item = (String, std::path::PathBuf)>,
) -> Result<Value, String> {
    let mut catalog = discover(web, administrator)?;
    // Package-owned assets disappear with their package; the shell has no module engine imports.
    for (id, folder) in packages {
        let descriptor = folder.join("page.json");
        let Ok(meta) = fs::symlink_metadata(&descriptor) else {
            continue;
        };
        if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 4096 {
            continue;
        }
        let Ok(bytes) = fs::read(descriptor) else {
            continue;
        };
        let Ok(page) = serde_json::from_slice::<Descriptor>(&bytes) else {
            continue;
        };
        if page.id != id || page.label.trim().is_empty() {
            continue;
        }
        let base = format!("/api/v3/modules/{id}/assets");
        let html = page
            .html
            .as_deref()
            .map(|name| asset(&folder, &base, name))
            .transpose();
        let css = page
            .css
            .unwrap_or_default()
            .iter()
            .map(|name| asset(&folder, &base, name))
            .collect::<Result<Vec<_>, _>>();
        let entry = page
            .entry
            .as_deref()
            .map(|name| asset(&folder, &base, name))
            .transpose();
        if let (Ok(html), Ok(css), Ok(entry)) = (html, css, entry) {
            catalog["main"].as_array_mut().unwrap().push(json!({"id":page.id,"label":page.label,"order":page.order,"html":html,"css":css,"entry":entry}));
        }
    }
    catalog["main"].as_array_mut().unwrap().sort_by(|a, b| {
        a["order"]
            .as_i64()
            .cmp(&b["order"].as_i64())
            .then_with(|| a["label"].as_str().cmp(&b["label"].as_str()))
    });
    Ok(catalog)
}
/// Read only the bounded public asset names after host admission and package selection.
pub async fn module_asset(root: &Path, name: &str) -> Response {
    use axum::response::IntoResponse;
    let mime = match name {
        "page.js" => "text/javascript; charset=utf-8",
        "page.css" => "text/css; charset=utf-8",
        "page.html" => "text/html; charset=utf-8",
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let path = root.join(name);
    let Ok(meta) = fs::symlink_metadata(&path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 256 * 1024 {
        return StatusCode::NOT_FOUND.into_response();
    }
    match tokio::fs::read(path).await {
        Ok(bytes) => (
            [
                (axum::http::header::CONTENT_TYPE, mime),
                (axum::http::header::CACHE_CONTROL, "no-store"),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Request;
    #[tokio::test]
    async fn live_ui_switch_and_saved_edits_are_visible() {
        let state = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let ui = root.path().join("web");
        fs::create_dir_all(&ui).unwrap();
        fs::create_dir(state.path().join("config")).unwrap();
        let config_path = state.path().join("config/app-settings.json");
        let mut config: Value = serde_json::from_str(r#"{"admin_database_encryption":{"enabled":false},"development":{"live_ui_editing":false}}"#).unwrap();
        fs::write(&config_path, config.to_string()).unwrap();
        assert!(crate::configuration::live_root(&config_path, &ui).is_none());
        config["development"]["live_ui_editing"] = json!(true);
        fs::write(&config_path, config.to_string()).unwrap();
        assert_eq!(
            crate::configuration::live_root(&config_path, &ui).unwrap(),
            ui
        );
        // Storage policy is preserved; switching does not require a restart.
        assert_eq!(config["admin_database_encryption"]["enabled"], false);
        for text in ["first edit", "saved edit"] {
            fs::write(root.path().join("web/index.html"), text).unwrap();
            let response = routes::<()>(&ui)
                .oneshot(
                    Request::builder()
                        .uri("/app")
                        .body(axum::body::Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let body = axum::body::to_bytes(response.into_body(), 1024)
                .await
                .unwrap();
            assert_eq!(body.as_ref(), text.as_bytes());
        }
        config["development"]["live_ui_editing"] = json!(false);
        fs::write(&config_path, config.to_string()).unwrap();
        assert!(crate::configuration::live_root(&config_path, &ui).is_none());
        // Invalid or missing settings and absent checkout mounts fail closed.
        fs::write(&config_path, "{}").unwrap();
        assert!(crate::configuration::live_root(&config_path, &ui).is_none());
        fs::write(&config_path, "{broken").unwrap();
        assert!(crate::configuration::live_root(&config_path, &ui).is_none());
        fs::remove_file(&config_path).unwrap();
        assert!(crate::configuration::live_root(&config_path, &ui).is_none());
    }

    #[tokio::test]
    async fn missing_file_named_like_a_folder_is_not_found() {
        let ui = tempfile::tempdir().unwrap();
        fs::create_dir(ui.path().join("vibrate")).unwrap();
        fs::write(ui.path().join("vibrate/vibrate.js"), "x").unwrap();
        for (path, status) in [
            ("/web/vibrate.js", StatusCode::NOT_FOUND),
            ("/web/vibrate/vibrate.js", StatusCode::OK),
        ] {
            for encoding in ["identity", "gzip, br"] {
                let response = routes::<()>(ui.path())
                    .oneshot(
                        Request::builder()
                            .uri(path)
                            .header(header::ACCEPT_ENCODING, encoding)
                            .body(axum::body::Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(response.status(), status, "{path} with {encoding}");
            }
        }
    }

    /// `web/` serves the landing page, shell, setup page, files and page catalog by itself,
    /// and nothing is served under the retired `/ui` path.
    #[tokio::test]
    async fn web_serves_alone() {
        let root = tempfile::tempdir().unwrap();
        let web = root.path().join("elsewhere");
        for (file, body) in [
            ("index.html", "<head><title>WebAgent</title></head>shell"),
            (
                "landing/landing.html",
                "<head><title>WebAgent</title></head>landing",
            ),
            ("setup/setup.html", "setup"),
            ("chat/a.js", "chat"),
            (PAGE_CATALOG, r#"{"pages":[{"id":"wiki","label":"Wiki"}]}"#),
        ] {
            fs::create_dir_all(web.join(file).parent().unwrap()).unwrap();
            fs::write(web.join(file), body).unwrap();
        }
        for (uri, status, needle) in [
            ("/", StatusCode::OK, "landing"),
            ("/app", StatusCode::OK, "shell"),
            ("/setup.html", StatusCode::OK, "setup"),
            ("/web/chat/a.js", StatusCode::OK, "chat"),
            ("/web/index.html", StatusCode::NOT_FOUND, ""),
            ("/ui", StatusCode::NOT_FOUND, ""),
        ] {
            let response = routes::<()>(&web)
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .body(axum::body::Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), status, "{uri}");
            let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
                .await
                .unwrap();
            assert!(String::from_utf8_lossy(&body).contains(needle), "{uri}");
        }
        assert_eq!(discover(&web, false).unwrap()["main"][0]["id"], "wiki");
    }

    #[tokio::test]
    async fn app_shell_carries_absolute_seo_tags_and_crawler_files() {
        let head = seo_head(
            "https://example.test",
            Some("Books & <sells>"),
            Some("Site"),
        );
        for tag in [
            r#"<link rel="canonical" href="https://example.test/">"#,
            r#"<meta property="og:image" content="https://example.test/web/og-card.png">"#,
            r#"<meta name="twitter:card" content="summary_large_image">"#,
            r#""@type":"WebSite""#,
            r#"<meta name="description" content="Books &amp; &lt;sells&gt;">"#,
            r#"<meta property="og:description" content="Books &amp; &lt;sells&gt;">"#,
            r#"<meta name="twitter:description" content="Books &amp; &lt;sells&gt;">"#,
            r#""description":"Site""#,
        ] {
            assert!(head.contains(tag), "{tag}");
        }
        // A page without a description in the settings gets no description tags at all.
        let bare = seo_head("https://example.test", None, None);
        assert!(!bare.contains("description"), "{bare}");
        assert!(bare.contains(r#"<link rel="canonical" href="https://example.test/">"#));
        assert!(
            robots("https://example.test").contains("Sitemap: https://example.test/sitemap.xml")
        );
        assert!(robots("https://example.test").contains("\nDisallow: /oauth/\n"));
        assert!(sitemap("https://example.test").contains("<loc>https://example.test/</loc>"));
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("web")).unwrap();
        fs::write(
            root.path().join("web/index.html"),
            "<head><title>WebAgent</title></head>",
        )
        .unwrap();
        fs::create_dir(root.path().join("web/landing")).unwrap();
        fs::write(
            root.path().join("web/landing/landing.html"),
            "<head><title>WebAgent</title></head><body>landing</body>",
        )
        .unwrap();
        fs::create_dir_all(root.path().join("web/shared-assets/brand")).unwrap();
        fs::write(
            root.path().join("web/shared-assets/brand/icon-192.png"),
            "picture",
        )
        .unwrap();
        let icon = routes::<()>(&root.path().join("web"))
            .oneshot(
                Request::builder()
                    .uri("/favicon.ico")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(icon.status(), StatusCode::OK);
        assert_eq!(icon.headers()[header::CONTENT_TYPE], "image/png");
        for uri in ["/web/index.html", "/web/"] {
            let response = routes::<()>(&root.path().join("web"))
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .body(axum::body::Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
        }
        for uri in ["/", "/app", "/robots.txt", "/sitemap.xml"] {
            let response = routes::<()>(&root.path().join("web"))
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .body(axum::body::Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{uri}");
            let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
                .await
                .unwrap();
            let body = String::from_utf8(body.to_vec()).unwrap();
            if uri == "/" || uri == "/app" {
                // The description tags come from the live settings file, so only the
                // tags every page carries are asserted here.
                assert!(body.starts_with("<head><title>WebAgent</title>\n<"));
                assert!(body.contains(r#"<link rel="canonical" href=""#));
            }
            match uri {
                "/" => assert!(body.ends_with("</script></head><body>landing</body>")),
                "/app" => assert!(body.ends_with("</script></head>")),
                _ => {}
            }
        }
    }

    /// A `web/` folder holding the page catalog file.
    fn catalog_root(listed: &str) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("web")).unwrap();
        fs::write(root.path().join("web").join(PAGE_CATALOG), listed).unwrap();
        root
    }

    #[test]
    fn discovers_listed_pages_in_order() {
        let root = catalog_root(
            r#"{"pages":[{"id":"later","label":"later","order":8},{"id":"first","label":"first","order":1}]}"#,
        );
        let pages = discover(&root.path().join("web"), false).unwrap();
        assert_eq!(pages["main"][0]["id"], "first");
        assert_eq!(pages["main"][1]["id"], "later");
        assert_eq!(pages["main"][1]["admin"], false);
    }

    #[test]
    fn rejects_bad_identities_and_duplicates() {
        for listed in [
            r#"{"pages":[{"id":"../app","label":"Agents"}]}"#,
            r#"{"pages":[{"id":"agents","label":" "}]}"#,
            r#"{"pages":[{"id":"agents","label":"A"},{"id":"agents","label":"B"}]}"#,
            "not json",
        ] {
            let root = catalog_root(listed);
            assert!(
                discover(&root.path().join("web"), false).is_err(),
                "{listed}"
            );
        }
    }

    #[test]
    fn administrator_pages_are_listed_only_for_administrators() {
        let root = catalog_root(
            r#"{"pages":[{"id":"agents","label":"agents","order":1},
                {"id":"builds","label":"builds","order":2,"admin":true}]}"#,
        );
        let ui = root.path().join("web");
        let ids = |pages: Value| -> Vec<String> {
            pages["main"]
                .as_array()
                .unwrap()
                .iter()
                .map(|page| page["id"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(ids(discover(&ui, false).unwrap()), ["agents"]);
        let pages = discover(&ui, true).unwrap();
        assert_eq!(ids(pages.clone()), ["agents", "builds"]);
        assert_eq!(pages["main"][1]["admin"], true);
        assert_eq!(pages["main"][0]["admin"], false);
    }

    #[test]
    fn administrator_files_are_recognised_however_the_path_is_spelled() {
        for path in [
            "/web//./admin/x.js",
            "/web/%41dmin/x.js",
            "/web/ad%6Din/x.js",
            "/web/admin/builds/page.js",
            "/web/Admin",
            "/web/%61dmin/x.js",
            "/web/chat/../admin/x.js",
        ] {
            assert!(administrator_file(path), "{path}");
        }
        for path in [
            "/ui",
            "/web/chat/admin/x.js",
            "/web/administration.js",
            "/website/admin/x.js",
            "/app",
            "/api/v3/pages/catalog",
        ] {
            assert!(!administrator_file(path), "{path}");
        }
    }
}

#[cfg(test)]
mod package_tests {
    use super::*;
    #[tokio::test]
    async fn validated_packages_and_asset_limits() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("web")).unwrap();
        fs::write(
            root.path().join("web").join(PAGE_CATALOG),
            r#"{"pages":[]}"#,
        )
        .unwrap();
        let package = tempfile::tempdir().unwrap();
        fs::write(package.path().join("page.js"), "export default {};").unwrap();
        fs::write(
            package.path().join("page.json"),
            r#"{"id":"demo","label":"Demo","entry":"page.js"}"#,
        )
        .unwrap();
        let packages = vec![("demo".into(), package.path().to_path_buf())];
        assert_eq!(
            catalog(&root.path().join("web"), false, packages.clone()).unwrap()["main"][0]["entry"],
            "/api/v3/modules/demo/assets/page.js"
        );
        let response = module_asset(package.path(), "page.js").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["cache-control"], "no-store");
        assert_eq!(
            module_asset(package.path(), "../page.js").await.status(),
            StatusCode::NOT_FOUND
        );
        fs::write(
            package.path().join("page.json"),
            r#"{"id":"demo","label":"Demo","entry":"../page.js"}"#,
        )
        .unwrap();
        assert!(
            catalog(&root.path().join("web"), false, packages).unwrap()["main"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        fs::write(package.path().join("page.js"), vec![0; 256 * 1024 + 1]).unwrap();
        assert_eq!(
            module_asset(package.path(), "page.js").await.status(),
            StatusCode::NOT_FOUND
        );
    }
}
