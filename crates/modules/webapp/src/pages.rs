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

/// The folder under `ui/main-panel/` whose pages and files only signed-in administrators get.
pub const ADMINISTRATOR_FOLDER: &str = "Administrator";
/// The folder under `web/` whose files only signed-in administrators get.
pub const WEB_ADMINISTRATOR_FOLDER: &str = "admin";

/// The new UI's folder, `web/`, kept beside the `ui/` folder it replaces page by page.
pub fn web_root(ui: &Path) -> PathBuf {
    ui.with_file_name("web")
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

/// Whether a request path names something in an administrator folder (`ui/main-panel/Administrator/`
/// or `web/admin/`), read the way the `/ui` and `/web` file servers resolve it (escapes decoded,
/// empty and `.` segments skipped). A `..` segment counts as inside, failing closed; the file
/// servers refuse those paths anyway.
pub fn administrator_file(path: &str) -> bool {
    // Only the `/ui` and `/web` trees serve files; the router matches those prefixes undecoded.
    if !path.starts_with("/ui") && !path.starts_with("/web") {
        return false;
    }
    let decoded = percent_decoded(path);
    let mut segments = decoded
        .split(|&b| b == b'/')
        .filter(|segment| !segment.is_empty() && *segment != b".");
    let folder: &[&[u8]] = match segments.next() {
        Some(b"ui") => &[b"main-panel", ADMINISTRATOR_FOLDER.as_bytes()],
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

/// The main pages in `ui/main-panel/`, plus the administrator pages in its `Administrator/`
/// folder when `administrator` is true; administrator pages carry `"admin": true`.
pub fn discover(ui: &Path, administrator: bool) -> Result<Value, String> {
    let root = ui.join("main-panel");
    let mut pages = Vec::new();
    collect_pages(&root, "/ui/main-panel", false, &mut pages)?;
    let folder = root.join(ADMINISTRATOR_FOLDER);
    if administrator && folder.is_dir() && !folder.is_symlink() {
        let base = format!("/ui/main-panel/{ADMINISTRATOR_FOLDER}");
        collect_pages(&folder, &base, true, &mut pages)?;
    }
    pages.sort_by(|a, b| {
        a["order"]
            .as_i64()
            .cmp(&b["order"].as_i64())
            .then_with(|| a["label"].as_str().cmp(&b["label"].as_str()))
    });
    Ok(json!({"main":pages}))
}

/// Adds the page described by each `<folder>/page.json` directly under `root`.
fn collect_pages(
    root: &Path,
    base: &str,
    admin: bool,
    pages: &mut Vec<Value>,
) -> Result<(), String> {
    for item in fs::read_dir(root).map_err(|e| format!("Cannot read main page directory: {e}"))? {
        let folder = item.map_err(|e| e.to_string())?.path();
        let name = folder.file_name().unwrap().to_string_lossy();
        if !folder.is_dir()
            || folder.is_symlink()
            || name.starts_with('_')
            || name.eq_ignore_ascii_case(ADMINISTRATOR_FOLDER)
        {
            continue;
        }
        let descriptor = folder.join("page.json");
        if !descriptor.is_file() {
            continue;
        }
        let page: Descriptor =
            serde_json::from_str(&fs::read_to_string(&descriptor).map_err(|e| e.to_string())?)
                .map_err(|e| format!("Invalid {}: {e}", descriptor.display()))?;
        let folder_name = folder.file_name().unwrap().to_string_lossy();
        if page.id != folder_name
            || page.label.trim().is_empty()
            || !page
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return Err(format!("Invalid page identity: {}", descriptor.display()));
        }
        if pages.iter().any(|known| known["id"] == page.id.as_str()) {
            return Err(format!("Duplicate page id: {}", descriptor.display()));
        }
        let base = format!("{base}/{}", page.id);
        let html = page
            .html
            .as_deref()
            .map(|name| asset(&folder, &base, name))
            .transpose()?;
        let css = page
            .css
            .unwrap_or_default()
            .iter()
            .map(|name| asset(&folder, &base, name))
            .collect::<Result<Vec<_>, _>>()?;
        let entry = page
            .entry
            .as_deref()
            .map(|name| asset(&folder, &base, name))
            .transpose()?;
        pages.push(json!({"id":page.id,"label":page.label,"order":page.order,
            "html":html,"css":css,"entry":entry,"admin":admin}));
    }
    Ok(())
}

const SEO_DESCRIPTION: &str =
    "WebAgent is a self-hostable AI agent harness: chat with capable agents, \
give them tools and automations, and build visual pages \u{2014} all in one app.";

/// Absolute origin for canonical/Open Graph URLs; never taken from the request Host header.
pub fn public_origin() -> String {
    std::env::var("V3_PUBLIC_ORIGIN")
        .unwrap_or_else(|_| "https://dev.webagent.live".into())
        .trim_end_matches('/')
        .to_owned()
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Search and social-preview tags for the app shell. Scrapers reject relative image/page URLs.
pub fn seo_head(origin: &str) -> String {
    let home = format!("{origin}/");
    let structured = json!([
        {"@context": "https://schema.org", "@type": "Organization", "name": "WebAgent", "url": home,
         "logo": format!("{origin}/ui/app-icon.svg"), "description": SEO_DESCRIPTION,
         "sameAs": ["https://github.com/botboss3000/webagent"]},
        {"@context": "https://schema.org", "@type": "WebSite", "name": "WebAgent", "url": home}
    ])
    .to_string()
    .replace("</", "<\\/");
    let (home, image, description) = (
        escape(&home),
        escape(&format!("{origin}/ui/og-card.png")),
        escape(SEO_DESCRIPTION),
    );
    format!(
        r#"<meta name="description" content="{description}">
<link rel="canonical" href="{home}">
<meta property="og:type" content="website">
<meta property="og:site_name" content="WebAgent">
<meta property="og:title" content="WebAgent">
<meta property="og:description" content="{description}">
<meta property="og:url" content="{home}">
<meta property="og:image" content="{image}">
<meta property="og:image:width" content="1200">
<meta property="og:image:height" content="630">
<meta property="og:image:alt" content="WebAgent">
<meta property="og:locale" content="en_US">
<meta name="twitter:card" content="summary_large_image">
<meta name="twitter:title" content="WebAgent">
<meta name="twitter:description" content="{description}">
<meta name="twitter:image" content="{image}">
<script type="application/ld+json">{structured}</script>"#
    )
}

pub fn robots(origin: &str) -> String {
    format!("User-agent: *\nDisallow: /api/\nDisallow: /embed/\nDisallow: /health/\nDisallow: /setup.html\n\nSitemap: {origin}/sitemap.xml\n")
}

pub fn sitemap(origin: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n  <url><loc>{0}/</loc></url>\n  <url><loc>{0}/wiki</loc></url>\n</urlset>\n",
        escape(origin)
    )
}

/// Serves the landing page (`/`) or app shell (`/app`) with the shared tags; both
/// canonicalize to `/` so search engines index the landing page.
async fn app_shell(index: PathBuf) -> Response {
    match tokio::fs::read_to_string(index).await {
        Ok(html) => (
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            html.replacen(
                "</title>",
                &format!("</title>\n{}", seo_head(&public_origin())),
                1,
            ),
        )
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

pub fn routes<S: Clone + Send + Sync + 'static>(ui: &Path) -> Router<S> {
    // `/app` is the new shell in `web/`; the old app stays readable at `/ui/index.html`.
    let (index, landing) = (
        web_root(ui).join("index.html"),
        ui.join("landing/landing.html"),
    );
    Router::new()
        .route("/app", get(move || app_shell(index.clone())))
        .route("/", get(move || app_shell(landing.clone())))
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
        .route_service("/setup.html", ServeFile::new(ui.join("setup.html")))
        .route("/config/ui/{*path}", get(config_ui))
        .route("/config/web/{*path}", get(config_web))
        .nest_service("/ui", ui_files(ui))
        // The new shell is served only at `/app`: its file is not a second address for it.
        .route("/web/index.html", get(|| async { StatusCode::NOT_FOUND }))
        .nest_service("/web", web_files(&web_root(ui)))
}

/// UI settings files live in `config/ui/` (read live, checkout first), served at
/// `/config/ui/<path>`; the `/ui/` tree serves only the released UI files.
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

fn ui_files(ui: &Path) -> tower::util::MapRequest<ServeDir, Strip> {
    ServeDir::new(ui).map_request(without_accept_encoding as Strip)
}

/// `web/` files without the folder-to-`index.html` fallback, so `/web/` is not the shell either.
fn web_files(web: &Path) -> tower::util::MapRequest<ServeDir, Strip> {
    ServeDir::new(web)
        .append_index_html_on_directories(false)
        .map_request(without_accept_encoding as Strip)
}

/// Package availability is supplied by Extensions; Webapp validates descriptors and assets.
pub fn catalog(
    ui: &Path,
    administrator: bool,
    packages: impl IntoIterator<Item = (String, std::path::PathBuf)>,
) -> Result<Value, String> {
    let mut catalog = discover(ui, administrator)?;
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
        let ui = root.path().join("ui");
        fs::create_dir_all(root.path().join("web")).unwrap();
        fs::create_dir(&ui).unwrap();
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
            ("/ui/vibrate.js", StatusCode::NOT_FOUND),
            ("/ui/vibrate/vibrate.js", StatusCode::OK),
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

    #[tokio::test]
    async fn web_files_are_served_from_the_folder_beside_ui() {
        let root = tempfile::tempdir().unwrap();
        let ui = root.path().join("ui");
        fs::create_dir_all(ui.join("chat")).unwrap();
        fs::create_dir_all(root.path().join("web/chat")).unwrap();
        fs::write(ui.join("chat/a.js"), "old").unwrap();
        fs::write(root.path().join("web/chat/a.js"), "new").unwrap();
        for (path, body) in [("/ui/chat/a.js", "old"), ("/web/chat/a.js", "new")] {
            let response = routes::<()>(&ui)
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .body(axum::body::Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            let bytes = axum::body::to_bytes(response.into_body(), 64)
                .await
                .unwrap();
            assert_eq!(bytes.as_ref(), body.as_bytes(), "{path}");
        }
    }

    #[tokio::test]
    async fn app_shell_carries_absolute_seo_tags_and_crawler_files() {
        let head = seo_head("https://example.test");
        for tag in [
            r#"<link rel="canonical" href="https://example.test/">"#,
            r#"<meta property="og:image" content="https://example.test/ui/og-card.png">"#,
            r#"<meta name="twitter:card" content="summary_large_image">"#,
            r#""@type":"WebSite""#,
        ] {
            assert!(head.contains(tag), "{tag}");
        }
        assert!(
            robots("https://example.test").contains("Sitemap: https://example.test/sitemap.xml")
        );
        assert!(sitemap("https://example.test").contains("<loc>https://example.test/</loc>"));
        let root = tempfile::tempdir().unwrap();
        let ui = root.path().join("ui");
        fs::create_dir_all(root.path().join("web")).unwrap();
        fs::create_dir(&ui).unwrap();
        fs::write(
            root.path().join("web/index.html"),
            "<head><title>WebAgent</title></head>",
        )
        .unwrap();
        fs::create_dir(&ui.join("landing")).unwrap();
        fs::write(
            &ui.join("landing/landing.html"),
            "<head><title>WebAgent</title></head><body>landing</body>",
        )
        .unwrap();
        for uri in ["/web/index.html", "/web/"] {
            let response = routes::<()>(&ui)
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
            let response = routes::<()>(&ui)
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
                assert!(
                    body.starts_with("<head><title>WebAgent</title>\n<meta name=\"description\"")
                );
            }
            match uri {
                "/" => assert!(body.ends_with("</script></head><body>landing</body>")),
                "/app" => assert!(body.ends_with("</script></head>")),
                _ => {}
            }
        }
    }

    #[test]
    fn discovers_drop_in_pages_in_order() {
        let root = tempfile::tempdir().unwrap();
        for (name, order) in [("later", 8), ("first", 1)] {
            let folder = root.path().join("main-panel").join(name);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("page.js"), "export function start() {}").unwrap();
            fs::write(
                folder.join("page.json"),
                format!(r#"{{"id":"{name}","label":"{name}","order":{order},"entry":"page.js"}}"#),
            )
            .unwrap();
        }
        let pages = discover(root.path(), false).unwrap();
        assert_eq!(pages["main"][0]["id"], "first");
        assert_eq!(pages["main"][1]["entry"], "/ui/main-panel/later/page.js");
    }
    #[test]
    fn rejects_asset_escape() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("main-panel/agents");
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("page.json"),
            r#"{"id":"agents","label":"Agents","entry":"../app.js"}"#,
        )
        .unwrap();
        assert!(discover(root.path(), false).is_err());
    }

    #[test]
    fn administrator_pages_are_listed_only_for_administrators() {
        let root = tempfile::tempdir().unwrap();
        for (folder, id) in [
            ("main-panel/agents", "agents"),
            ("main-panel/Administrator/builds", "builds"),
        ] {
            let folder = root.path().join(folder);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("page.js"), "export function start() {}").unwrap();
            fs::write(
                folder.join("page.json"),
                format!(r#"{{"id":"{id}","label":"{id}","entry":"page.js"}}"#),
            )
            .unwrap();
        }
        let ids = |pages: Value| -> Vec<String> {
            pages["main"]
                .as_array()
                .unwrap()
                .iter()
                .map(|page| page["id"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(ids(discover(root.path(), false).unwrap()), ["agents"]);
        let pages = discover(root.path(), true).unwrap();
        assert_eq!(ids(pages.clone()), ["agents", "builds"]);
        assert_eq!(
            pages["main"][1]["entry"],
            "/ui/main-panel/Administrator/builds/page.js"
        );
        assert_eq!(pages["main"][1]["admin"], true);
        assert_eq!(pages["main"][0]["admin"], false);
        // An administrator page may not reuse a public page's id.
        let twin = root.path().join("main-panel/Administrator/agents");
        fs::create_dir_all(&twin).unwrap();
        fs::write(twin.join("page.json"), r#"{"id":"agents","label":"Twin"}"#).unwrap();
        assert!(discover(root.path(), true).is_err());
        assert!(discover(root.path(), false).is_ok());
    }

    #[test]
    fn administrator_files_are_recognised_however_the_path_is_spelled() {
        for path in [
            "/ui/main-panel/Administrator/builds/builds-page.js",
            "/ui/main-panel/Administrator",
            "/ui/main-panel/administrator/app/app-page.css",
            "/ui//main-panel/./Administrator/x.js",
            "/ui/main-panel/%41dministrator/x.js",
            "/ui/main%2Dpanel/Administrator/x.js",
            "/ui/main-panel/agents/../Administrator/x.js",
            "/web/admin/builds/page.js",
            "/web/Admin",
            "/web/%61dmin/x.js",
            "/web/chat/../admin/x.js",
        ] {
            assert!(administrator_file(path), "{path}");
        }
        for path in [
            "/ui/main-panel/agents/agents.css",
            "/ui/main-panel/notifications/notifications-page.js",
            "/ui/shared/Administrator/x.js",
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
        fs::create_dir(root.path().join("main-panel")).unwrap();
        let package = tempfile::tempdir().unwrap();
        fs::write(package.path().join("page.js"), "export default {};").unwrap();
        fs::write(
            package.path().join("page.json"),
            r#"{"id":"demo","label":"Demo","entry":"page.js"}"#,
        )
        .unwrap();
        let packages = vec![("demo".into(), package.path().to_path_buf())];
        assert_eq!(
            catalog(root.path(), false, packages.clone()).unwrap()["main"][0]["entry"],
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
        assert!(catalog(root.path(), false, packages).unwrap()["main"]
            .as_array()
            .unwrap()
            .is_empty());
        fs::write(package.path().join("page.js"), vec![0; 256 * 1024 + 1]).unwrap();
        assert_eq!(
            module_asset(package.path(), "page.js").await.status(),
            StatusCode::NOT_FOUND
        );
    }
}
