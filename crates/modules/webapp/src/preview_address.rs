//! The separate web address for page previews (docs/page-previews.md): its settings, and what it
//! answers. Nothing here can reach the app: an answer is made only from a preview's own files,
//! the release's screen files, the public screen settings and the sample data file.
use anyhow::{anyhow, ensure, Result};
use axum::{
    body::Body,
    http::{header, HeaderMap, HeaderValue, Method, Request, StatusCode},
    response::{IntoResponse, Response},
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tower::ServiceExt;

/// The sample answers, in the release's `web/` folder.
pub const SAMPLES: &str = "shell/preview-samples.json";
/// The largest preview file served.
const FILE_LIMIT: u64 = 8 * 1024 * 1024;
/// Why a request that would change something is refused.
pub const NOTHING_SAVED: &str = "This is a preview: nothing is saved or sent.";
/// Why a read the sample data has no answer for is refused.
pub const NOT_IN_PREVIEW: &str = "This is not part of the preview's sample data.";
/// The preview pages may load and call only their own address, and no page may frame them.
const PAGE_RULES: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' data: blob:; connect-src 'self'; object-src 'none'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'";

/// `page_previews` in the app settings: the address, and whether it answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    /// `https://<host>`, with no path.
    pub origin: String,
    pub host: String,
    pub enabled: bool,
}

/// What the settings file says about the preview address.
pub enum Setting {
    None,
    At(Address),
    /// The file cannot be read as settings, so the address may exist and is not known.
    Unreadable,
}

/// The preview address in the settings file `file`. Only this section is checked, so a mistake
/// elsewhere in the file cannot make the preview address unknown.
pub fn setting(file: &Path) -> Setting {
    let parse = |bytes: &[u8]| -> Result<Option<Address>> {
        let settings: Value = serde_json::from_slice(bytes)?;
        ensure!(settings.is_object(), "app-settings.json must be an object");
        address(&settings)
    };
    match webagent_configuration::live::parsed_path(file, 64 * 1024, parse) {
        Ok(Some(address)) => Setting::At(address),
        Ok(None) => Setting::None,
        Err(error) if webagent_configuration::live::missing(&error) => Setting::None,
        Err(_) => Setting::Unreadable,
    }
}

/// The preview address the settings name, or `None` when they name none.
pub fn address(settings: &Value) -> Result<Option<Address>> {
    let Some(section) = settings.get("page_previews") else {
        return Ok(None);
    };
    let section = section
        .as_object()
        .ok_or_else(|| anyhow!("page_previews must be an object"))?;
    let enabled = match section.get("enabled") {
        None => false,
        Some(value) => value
            .as_bool()
            .ok_or_else(|| anyhow!("page_previews.enabled must be true or false"))?,
    };
    let address = match section.get("address") {
        None => "",
        Some(value) => value
            .as_str()
            .ok_or_else(|| anyhow!("page_previews.address must be text"))?,
    };
    if address.is_empty() {
        ensure!(!enabled, "page_previews.enabled needs an address");
        return Ok(None);
    }
    let host = address
        .strip_prefix("https://")
        .filter(|host| host_name(host))
        .ok_or_else(|| {
            anyhow!("page_previews.address must be https:// and a lower-case host name only")
        })?;
    // A page under the app's own domain can plant cookies the app receives, and the browser
    // sends the app's cookies with that page's requests, so only another domain will do.
    let own = app_host();
    ensure!(
        domain(&own) != domain(host),
        "page_previews.address must be on another domain than the app's own address"
    );
    Ok(Some(Address {
        origin: address.to_owned(),
        host: host.to_owned(),
        enabled,
    }))
}

/// The host of the app's own public address.
fn app_host() -> String {
    let own = crate::pages::public_origin();
    plain_host(
        own.split_once("://")
            .map_or(own.as_str(), |(_, rest)| rest)
            .as_bytes(),
    )
}

/// The last two labels of a host name.
fn domain(host: &str) -> &str {
    host.rmatch_indices('.')
        .nth(1)
        .map_or(host, |(dot, _)| &host[dot + 1..])
}

/// A DNS name of at least two labels that is not an IP address.
fn host_name(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    host.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        && labels
            .last()
            .is_some_and(|last| last.bytes().any(|b| b.is_ascii_lowercase()))
}

/// A host as sent, without its port, a final dot or capitals.
fn plain_host(sent: &[u8]) -> String {
    let sent = String::from_utf8_lossy(sent).trim().to_ascii_lowercase();
    let host = sent.split(':').next().unwrap_or_default();
    host.trim_end_matches('.').to_owned()
}

/// The hosts a request names, in its host header and its own address.
fn hosts<'a>(
    uri: &'a axum::http::Uri,
    headers: &'a HeaderMap,
) -> impl Iterator<Item = String> + 'a {
    headers
        .get_all(header::HOST)
        .iter()
        .map(HeaderValue::as_bytes)
        .chain(uri.host().map(str::as_bytes))
        .map(plain_host)
}

/// Whether a request names `address` as its host.
pub fn names(address: &Address, uri: &axum::http::Uri, headers: &HeaderMap) -> bool {
    hosts(uri, headers).any(|host| host == address.host)
}

/// Whether a request names a public host outside the app's own domain: while the settings cannot be
/// read, any such host may be the preview address.
pub fn unknown_host(uri: &axum::http::Uri, headers: &HeaderMap) -> bool {
    let own = app_host();
    hosts(uri, headers).any(|host| host_name(&host) && domain(&host) != domain(&own))
}

/// Opens the folder `parts` lead to under `root`, following no link on the way.
#[cfg(unix)]
fn open_folder(root: &Path, parts: &[&str]) -> Option<rustix::fd::OwnedFd> {
    use rustix::fs::{open, openat, Mode, OFlags};
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut folder = open(root, flags, Mode::empty()).ok()?;
    for part in parts {
        if part.is_empty() || matches!(*part, "." | "..") || part.contains(['/', '\\', '\0']) {
            return None;
        }
        folder = openat(&folder, *part, flags, Mode::empty()).ok()?;
    }
    Some(folder)
}

/// Whether the preview folder is there: `<workspace>/previews/<variant>/web`, no part a link.
#[cfg(unix)]
pub fn exists(workspace: &Path, variant: &str) -> bool {
    open_folder(workspace, &["previews", variant, "web"]).is_some()
}
#[cfg(not(unix))]
pub fn exists(_workspace: &Path, _variant: &str) -> bool {
    false
}

/// The preview's own copy of the UI file `relative` (under `web/`), or `None`. The agent can
/// change its workspace at any moment, so every step is opened without following links and the
/// file that was checked is the file that is read.
#[cfg(unix)]
fn variant_file(workspace: &Path, variant: &str, relative: &str) -> Option<std::fs::File> {
    use rustix::fs::{openat, Mode, OFlags};
    let mut parts = vec!["previews", variant, "web"];
    parts.extend(relative.split('/'));
    let name = parts.pop()?;
    if name.is_empty() || matches!(name, "." | "..") || name.contains(['\\', '\0']) {
        return None;
    }
    let folder = open_folder(workspace, &parts)?;
    // NONBLOCK: a named pipe in the folder must not hold the request.
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = std::fs::File::from(openat(&folder, name, flags, Mode::empty()).ok()?);
    let about = file.metadata().ok()?;
    (about.is_file() && about.len() <= FILE_LIMIT).then_some(file)
}
#[cfg(not(unix))]
fn variant_file(_workspace: &Path, _variant: &str, _relative: &str) -> Option<std::fs::File> {
    None
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit_once('.').map_or("", |(_, ending)| ending) {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "woff2" => "font/woff2",
        "txt" | "md" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// The sample answer for an API path. A `*` in a sample's path stands for one part of it; a
/// path written out in full wins.
fn sample<'a>(samples: &'a Value, path: &str) -> Option<&'a Value> {
    let answers = samples["answers"].as_object()?;
    if let Some(answer) = answers.get(path) {
        return Some(answer);
    }
    let parts: Vec<&str> = path.split('/').collect();
    answers
        .iter()
        .find(|(pattern, _)| {
            let wanted: Vec<&str> = pattern.split('/').collect();
            wanted.len() == parts.len()
                && wanted
                    .iter()
                    .zip(&parts)
                    .all(|(wanted, part)| (*wanted == "*" && !part.is_empty()) || wanted == part)
        })
        .map(|(_, answer)| answer)
}

fn refused(status: StatusCode, why: &str) -> Response {
    (status, axum::Json(json!({ "error": why }))).into_response()
}

/// The headers every answer of the preview address carries.
pub fn sealed(mut response: Response) -> Response {
    let headers = response.headers_mut();
    for (name, value) in [
        ("content-security-policy", PAGE_RULES),
        // The app's tab and the preview's tab cannot reach each other.
        ("cross-origin-opener-policy", "same-origin"),
        ("cross-origin-resource-policy", "same-origin"),
        ("x-robots-tag", "noindex, nofollow"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

/// The page shown when there is no preview to show, whatever the reason.
pub fn ended() -> Response {
    sealed(
        (
            StatusCode::FORBIDDEN,
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            "<!DOCTYPE html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>Preview ended</title><body style=\"font:16px system-ui;margin:20vh auto;max-width:28rem;padding:0 1rem\"><h1>This preview has ended</h1><p>Open it again from the preview card in your chat.</p>",
        )
            .into_response(),
    )
}

/// What the preview address answers to a request that holds a valid preview: `variant` of
/// `workspace`, over the screen files in `web`.
pub async fn respond(
    web: &Path,
    workspace: PathBuf,
    variant: String,
    request: Request<Body>,
) -> Response {
    sealed(answer(web, workspace, variant, request).await)
}

async fn answer(
    web: &Path,
    workspace: PathBuf,
    variant: String,
    request: Request<Body>,
) -> Response {
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return refused(StatusCode::FORBIDDEN, NOTHING_SAVED);
    }
    let path = request.uri().path().to_owned();
    if path == "/" {
        return axum::response::Redirect::to("/app").into_response();
    }
    let relative = match path.as_str() {
        "/app" => Some("index.html"),
        "/web/index.html" => return StatusCode::NOT_FOUND.into_response(),
        path if crate::pages::agent_page(path) => Some("index.html"),
        path => path.strip_prefix("/web/"),
    };
    if let Some(relative) = relative {
        if crate::pages::administrator_file(&path) {
            return StatusCode::NOT_FOUND.into_response();
        }
        let name = relative.to_owned();
        let own = tokio::task::spawn_blocking(move || variant_file(&workspace, &variant, &name));
        let body = match own.await {
            // Sent piece by piece, so many slow readers of a large file hold little memory.
            Ok(Some(file)) => {
                use tokio::io::AsyncReadExt;
                let file = tokio::fs::File::from_std(file).take(FILE_LIMIT);
                Body::from_stream(tokio_util::io::ReaderStream::new(file))
            }
            // The app's page without the search text the real address adds.
            _ if relative == "index.html" => match tokio::fs::read(web.join("index.html")).await {
                Ok(bytes) => Body::from(bytes),
                Err(_) => return StatusCode::NOT_FOUND.into_response(),
            },
            _ => return files(web, request).await,
        };
        return ([(header::CONTENT_TYPE, content_type(relative))], body).into_response();
    }
    if let Some(file) = path.strip_prefix("/config/web/chat/") {
        if let Some(answer) = chat_settings(file, request.uri().query()) {
            return answer;
        }
    }
    if path.starts_with("/config/web/") || path.starts_with("/config/ui/") {
        return files(web, request).await;
    }
    if path.starts_with("/api/") {
        let samples = tokio::fs::read(web.join(SAMPLES)).await.ok();
        let samples: Value = samples
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        return match sample(&samples, &path) {
            Some(answer) => axum::Json(answer).into_response(),
            None => refused(StatusCode::NOT_FOUND, NOT_IN_PREVIEW),
        };
    }
    StatusCode::NOT_FOUND.into_response()
}

/// The release's own public files, through the router that has no application state.
async fn files(web: &Path, request: Request<Body>) -> Response {
    match crate::pages::routes::<()>(web).oneshot(request).await {
        Ok(response) => response,
        Err(never) => match never {},
    }
}

/// A chat settings file as the app's own values for `profile`, or `None` for the plain file.
fn chat_settings(file: &str, query: Option<&str>) -> Option<Response> {
    let profile = query?
        .split('&')
        .find_map(|pair| pair.strip_prefix("profile="))?;
    let found = crate::web_config::load_live().ok().and_then(|loaded| {
        crate::web_config::resolve_file(&loaded.base, file, profile, &json!({}))
            .ok()
            .flatten()
    });
    Some(match found {
        Some(found) => axum::Json(found.document).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(address: &str, enabled: bool) -> Value {
        json!({"page_previews":{"address":address,"enabled":enabled}})
    }

    #[test]
    fn only_a_separate_https_host_name_is_an_address() {
        assert_eq!(address(&json!({})).unwrap(), None);
        assert_eq!(address(&at("", false)).unwrap(), None);
        let found = address(&at("https://preview.example.test", true)).unwrap();
        assert_eq!(found.unwrap().host, "preview.example.test");
        for wrong in [
            at("", true),
            at("http://preview.example.test", true),
            at("https://preview.example.test/", true),
            at("https://preview.example.test:8443", true),
            at("https://Preview.example.test", true),
            at("https://me@preview.example.test", true),
            at("https://100.87.9.65", true),
            at("https://localhost", true),
            at(&crate::pages::public_origin(), true),
            at(&format!("https://preview.{}", domain(&app_host())), true),
            at(&format!("https://{}", domain(&app_host())), true),
            json!({"page_previews":{"address":1}}),
            json!({"page_previews":{"enabled":"yes"}}),
            json!({"page_previews":true}),
        ] {
            assert!(address(&wrong).is_err(), "{wrong}");
            assert!(crate::configuration::validate_app_settings(&wrong).is_err());
        }
    }

    #[test]
    fn the_address_is_recognised_however_the_host_is_spelled() {
        let own = address(&at("https://preview.example.test", true))
            .unwrap()
            .unwrap();
        let sent = |uri: &str, hosts: &[&str]| {
            let mut headers = HeaderMap::new();
            for host in hosts {
                headers.append(header::HOST, HeaderValue::from_str(host).unwrap());
            }
            names(&own, &uri.parse().unwrap(), &headers)
        };
        assert!(sent("/app", &["preview.example.test"]));
        assert!(sent("/app", &["PREVIEW.example.test:443"]));
        assert!(sent("/app", &["preview.example.test."]));
        assert!(sent("/app", &["preview.example.test.:443"]));
        assert!(sent("/app", &["app.example.test", "preview.example.test"]));
        assert!(sent(
            "https://preview.example.test/app",
            &["app.example.test"]
        ));
        assert!(!sent("/app", &["example.test"]));
        assert!(!sent("/app", &["preview.example.test.other.test"]));
        assert!(!sent("/app", &[]));
    }

    #[test]
    fn unreadable_settings_leave_only_the_apps_own_hosts() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("app-settings.json");
        assert!(matches!(setting(&file), Setting::None));
        // A mistake in another section does not hide the address.
        let mut settings = at("https://preview.example.test", true);
        settings["ui"] = json!(false);
        std::fs::write(&file, settings.to_string()).unwrap();
        assert!(matches!(setting(&file), Setting::At(_)));
        for broken in ["{", "[]", "null"] {
            std::fs::write(&file, broken).unwrap();
            assert!(matches!(setting(&file), Setting::Unreadable), "{broken}");
        }
        let unknown = |host: &str| {
            let headers = HeaderMap::from_iter([(header::HOST, host.parse().unwrap())]);
            unknown_host(&axum::http::Uri::default(), &headers)
        };
        assert!(unknown("preview.example.test"));
        for own in [
            app_host().as_str(),
            "100.87.9.65:8081",
            "127.0.0.1:8080",
            "localhost",
            "app:8080",
        ] {
            assert!(!unknown(own), "{own}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_preview_file_is_never_read_through_a_link() {
        use std::io::Read;
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let (workspace, secret) = (root.path().join("w"), root.path().join("secret"));
        let web = workspace.join("previews/option-a/web");
        std::fs::create_dir_all(web.join("chat")).unwrap();
        std::fs::create_dir_all(secret.join("web")).unwrap();
        for file in [
            web.join("chat/a.js"),
            secret.join("key"),
            secret.join("web/key"),
        ] {
            std::fs::write(file, "x").unwrap();
        }
        let read = |variant: &str, file: &str| {
            let mut text = Vec::new();
            let mut file = variant_file(&workspace, variant, file)?;
            file.read_to_end(&mut text).ok()?;
            Some(text)
        };
        assert!(exists(&workspace, "option-a"));
        assert_eq!(read("option-a", "chat/a.js").as_deref(), Some(&b"x"[..]));
        assert!(read("option-a", "chat").is_none());
        for outside in [
            "../../../../secret/key",
            "chat/../../web/chat/a.js",
            "",
            "/etc/hostname",
        ] {
            assert!(read("option-a", outside).is_none(), "{outside}");
        }
        symlink(secret.join("key"), web.join("file")).unwrap();
        symlink(&secret, web.join("folder")).unwrap();
        symlink(&secret, workspace.join("previews/linked")).unwrap();
        std::fs::create_dir(workspace.join("previews/half")).unwrap();
        symlink(secret.join("web"), workspace.join("previews/half/web")).unwrap();
        assert!(read("option-a", "file").is_none());
        assert!(read("option-a", "folder/key").is_none());
        for variant in ["linked", "half", "absent"] {
            assert!(!exists(&workspace, variant), "{variant}");
            assert!(read(variant, "key").is_none(), "{variant}");
        }
        // A workspace folder that is itself a link is refused too.
        symlink(&workspace, root.path().join("w2")).unwrap();
        assert!(!exists(&root.path().join("w2"), "option-a"));
    }

    #[test]
    fn a_sample_path_matches_part_by_part() {
        let samples = json!({"answers":{
            "/api/v3/sessions/*":{"any":1},"/api/v3/sessions/stats":{"stats":1}}});
        assert_eq!(sample(&samples, "/api/v3/sessions/a").unwrap()["any"], 1);
        assert_eq!(
            sample(&samples, "/api/v3/sessions/stats").unwrap()["stats"],
            1
        );
        for unknown in [
            "/api/v3/sessions",
            "/api/v3/sessions/",
            "/api/v3/sessions/a/b",
        ] {
            assert!(sample(&samples, unknown).is_none(), "{unknown}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn only_preview_files_screen_files_and_samples_are_answered() {
        let root = tempfile::tempdir().unwrap();
        let (web, workspace) = (root.path().join("web"), root.path().join("w"));
        let own = workspace.join("previews/option-a/web");
        for (file, text) in [
            (web.join("index.html"), "release page"),
            (web.join("chat/a.css"), "release a"),
            (web.join("chat/b.css"), "release b"),
            (web.join("admin/secret.js"), "admin"),
            (
                web.join(SAMPLES),
                r#"{"answers":{"/api/v3/auth/me":{"user":"sample"}}}"#,
            ),
            (own.join("chat/a.css"), "preview a"),
            (own.join("admin/secret.js"), "preview admin"),
            (own.join("shell/preview-samples.json"), "{}"),
        ] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        let ask = |method: &str, path: &str| {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .body(Body::empty())
                .unwrap();
            respond(&web, workspace.clone(), "option-a".into(), request)
        };
        let text = |response: Response| async {
            let bytes = axum::body::to_bytes(response.into_body(), 65536).await;
            String::from_utf8(bytes.unwrap().to_vec()).unwrap()
        };
        for (path, wanted) in [
            ("/app", "release page"),
            ("/web/chat/a.css", "preview a"),
            ("/web/chat/b.css", "release b"),
            ("/api/v3/auth/me", r#"{"user":"sample"}"#),
        ] {
            let response = ask("GET", path).await;
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            assert_eq!(
                response.headers()["cross-origin-opener-policy"],
                "same-origin"
            );
            assert!(response.headers().contains_key("content-security-policy"));
            assert_eq!(text(response).await, wanted, "{path}");
        }
        for path in [
            "/web/admin/secret.js",
            "/web/%61dmin/secret.js",
            "/web/index.html",
            "/web/missing.js",
            "/setup.html",
            "/robots.txt",
            "/health/ready",
            "/wiki",
            "/embed/a",
            "/panel",
            "/chat-images/a/b",
            "/api/v3/sessions",
        ] {
            assert_eq!(
                ask("GET", path).await.status(),
                StatusCode::NOT_FOUND,
                "{path}"
            );
        }
        for method in ["POST", "PUT", "PATCH", "DELETE", "OPTIONS"] {
            for path in ["/app", "/api/v3/auth/me", "/api/v3/approvals/a/decision"] {
                let response = ask(method, path).await;
                assert_eq!(response.status(), StatusCode::FORBIDDEN, "{method} {path}");
                assert!(text(response).await.contains(NOTHING_SAVED));
            }
        }
    }
}
