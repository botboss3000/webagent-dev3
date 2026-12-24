//! The separate preview address on the app's side (docs/page-previews.md): who may open a
//! preview there, and the gate that keeps every app route away from that address. What the
//! address answers is `webagent_webapp::preview_address`, which cannot reach the app.
use axum::{
    extract::{Path as RoutePath, Request},
    http::{header, HeaderMap, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{LazyLock, Mutex},
};
use webagent_accounts_host::AccountsStore;
use webagent_webapp::preview_address::{self as answers, Address, Setting};

/// Holds the opened preview at the preview address; `__Host-` keeps any other address from
/// setting it.
const COOKIE: &str = "__Host-page_preview";
/// How long an opened preview lasts.
const VIEW_SECONDS: u64 = 12 * 3600;
/// How long the pass in a fresh link may be used, once.
const PASS_SECONDS: u64 = 120;
/// Unused passes kept for one account; the oldest go first.
const PASSES_PER_USER: usize = 8;
/// Binds the sealed cookie to this one use, so no other sealed data can stand in for it.
const SEAL: &[u8] = b"webagent page preview view v1";

/// The same for an agent's pass ([`look`]).
const LOOK_SEAL: &[u8] = b"webagent page preview agent pass v1";

/// One opened preview: whose, and which variant of which session's workspace.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct View {
    user_id: String,
    /// The account's sign-in generation; a changed password or a removed account ends the view.
    generation: Value,
    session_id: String,
    variant: String,
    expires: u64,
}

/// Unused passes by digest, each with the end of its use. A restart drops them; opened previews
/// go on, because the cookie holds them.
static PASSES: LazyLock<Mutex<HashMap<String, (View, u64)>>> = LazyLock::new(Default::default);

/// Agents' passes already used, by digest, each with the end of its use.
static USED: LazyLock<Mutex<HashMap<String, u64>>> = LazyLock::new(Default::default);

#[cfg(test)]
thread_local! {
    /// The settings file of the current test instead of the live one.
    static SETTINGS: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    /// The workspaces folder of the current test.
    static WORKSPACES: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    /// The screen files of the current test.
    static WEB: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// What the live app settings say about the preview address.
fn setting() -> Setting {
    let file = PathBuf::from(webagent_webapp::configuration::LIVE_SETTINGS);
    #[cfg(test)]
    let file = SETTINGS.with_borrow(|set| set.clone()).unwrap_or(file);
    answers::setting(&file)
}

/// The preview address a request came to, `Ok(None)` when it came to the app, or an error when
/// the settings cannot be read and the host is none of the app's own.
fn reached(uri: &axum::http::Uri, headers: &HeaderMap) -> Result<Option<Address>, ()> {
    match setting() {
        Setting::At(own) if answers::names(&own, uri, headers) => Ok(Some(own)),
        Setting::Unreadable if answers::unknown_host(uri, headers) => Err(()),
        _ => Ok(None),
    }
}

/// Whether a request came to the preview address.
pub(super) fn requested(headers: &HeaderMap) -> bool {
    !matches!(reached(&axum::http::Uri::default(), headers), Ok(None))
}

/// The administrator `user_id` with their current sign-in generation, or `None`.
async fn administrator_generation(app: &crate::App, user_id: &str) -> Option<Value> {
    let account = app.store.account_by_id(user_id).await.ok()??;
    let principal = crate::access::Principal::from_account(&account).ok()?;
    (principal.active() && principal.administrator() && !account["generation"].is_null())
        .then(|| account["generation"].clone())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Choice {
    variant: String,
    /// The session whose workspace holds the variant: this chat (the default) or one of its
    /// sub-agent sessions, which keep their variants in their own workspaces.
    #[serde(default)]
    source_session: Option<String>,
}

fn variant_ok(variant: &str) -> bool {
    (1..=32).contains(&variant.len())
        && variant
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

fn session_ok(sid: &str) -> bool {
    uuid::Uuid::parse_str(sid).is_ok_and(|id| id.hyphenated().to_string() == sid)
}

fn cookie_value<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .find_map(|pair| pair.trim().strip_prefix(name)?.strip_prefix('='))
}

/// The conversation tree's root of session `sid`, from its spawn record (itself when it was not
/// spawned). The caller's own store finds only the caller's records.
async fn tree_root(app: &crate::App, sid: &str) -> Option<String> {
    let origin = app
        .store
        .get(&format!("core_spawn_origin:{sid}"))
        .await
        .ok()
        .flatten();
    Some(
        origin
            .as_ref()
            .and_then(|origin| origin["root_session_id"].as_str())
            .unwrap_or(sid)
            .to_owned(),
    )
}

/// The session whose workspace holds the variant: `sid`, or a sub-agent of this chat, never
/// another tree.
async fn source(app: &crate::App, sid: &str, named: Option<String>) -> Result<String, Refusal> {
    let source = named.unwrap_or_else(|| sid.to_owned());
    if source != sid
        && (!session_ok(&source) || tree_root(app, &source).await != tree_root(app, sid).await)
    {
        return Err((StatusCode::FORBIDDEN, "Not a session of this conversation"));
    }
    Ok(source)
}

/// Why a preview does not open.
type Refusal = (StatusCode, &'static str);
const NOT_ADMINISTRATOR: &str = "Only an administrator can open page previews, in their own chat";
const NOT_SET_UP: &str = "Page previews aren't set up yet. An administrator needs to connect the \
                          preview address first.";

/// The preview `choice` names for administrator `user_id` in their own chat `sid`, with the
/// address it opens at. `app` holds that user's own store.
async fn chosen(
    app: &crate::App,
    user_id: &str,
    sid: &str,
    choice: Choice,
) -> Result<(Address, View), Refusal> {
    let Some(generation) = administrator_generation(app, user_id).await else {
        return Err((StatusCode::UNAUTHORIZED, NOT_ADMINISTRATOR));
    };
    let own = match setting() {
        Setting::At(own) if own.enabled => own,
        _ => return Err((StatusCode::NOT_FOUND, NOT_SET_UP)),
    };
    let variant = choice.variant;
    if !variant_ok(&variant) {
        return Err((StatusCode::BAD_REQUEST, "Invalid variant"));
    }
    let source = source(app, sid, choice.source_session).await?;
    if !session_ok(&source) {
        return Err((StatusCode::BAD_REQUEST, "Invalid session"));
    }
    // The caller's own store finds only sessions the caller owns.
    let session = webagent_host_core::key("session", &source);
    if !matches!(app.store.get(&session).await, Ok(Some(_))) {
        return Err((StatusCode::NOT_FOUND, "Session not found"));
    }
    if !answers::exists(&workspace(&source), &variant) {
        return Err((StatusCode::NOT_FOUND, "Preview not found"));
    }
    let view = View {
        user_id: user_id.to_owned(),
        generation,
        session_id: source,
        variant,
        expires: webagent_host_core::now() + VIEW_SECONDS,
    };
    Ok((own, view))
}

/// `POST /api/v3/sessions/{sid}/page-preview` with the variant (and `source_session`): a link
/// that opens this one preview, once, at the preview address.
pub(crate) async fn open(
    axum::Extension(app): axum::Extension<crate::App>,
    axum::Extension(identity): axum::Extension<Value>,
    RoutePath(sid): RoutePath<String>,
    Json(choice): Json<Choice>,
) -> Response {
    if let Err(error) = crate::phase3_api::administrator(&app, &identity).await {
        return error.into_response();
    }
    let user_id = identity["_user_id"].as_str().unwrap_or_default();
    let (own, view) = match chosen(&app, user_id, &sid, choice).await {
        Ok(chosen) => chosen,
        Err(refusal) => return refusal.into_response(),
    };
    // Two random UUIDs: 244 random bits.
    let pass = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    keep(&pass, view, webagent_host_core::now());
    Json(json!({"url": format!("{}/open?pass={pass}", own.origin), "expires_in": PASS_SECONDS}))
        .into_response()
}

/// A preview for an agent's own signed-out browser: the address and a link that opens it once.
/// The link goes only to that browser, never to the agent.
pub(crate) struct Look {
    pub(crate) origin: String,
    pub(crate) link: String,
}

/// Why an agent gets no preview: the result's `error_kind` and its text.
pub(crate) type NoLook = (&'static str, &'static str);

/// [`Look`] at `variant` for a run in chat `sid`, or why not. `actor` is the person the run
/// acts for: an administrator, in a chat of their own. Another person writing in a shared chat
/// never gets the owner's rights here.
pub(crate) async fn look(
    app: &crate::App,
    actor: &str,
    sid: &str,
    variant: &str,
    source_session: Option<&str>,
) -> anyhow::Result<Result<Look, NoLook>> {
    let mut own_app = app.clone();
    own_app.store = app.store.for_user(actor).await?;
    let choice = Choice {
        variant: variant.to_owned(),
        source_session: source_session.map(str::to_owned),
    };
    let (own, view) = match chosen(&own_app, actor, sid, choice).await {
        Ok(chosen) => chosen,
        // Nothing the agent does differently changes these two (docs/auto-plus.md).
        Err((_, why)) if [NOT_ADMINISTRATOR, NOT_SET_UP].contains(&why) => {
            return Ok(Err(("preview_unavailable", why)))
        }
        Err((_, why)) => return Ok(Err(("preview_not_found", why))),
    };
    // Agents run in another process than the one that answers the preview address, so the pass
    // carries its preview, sealed, instead of naming one kept in memory.
    let until = webagent_host_core::now() + PASS_SECONDS;
    let pass = hex::encode(
        app.store
            .codec
            .seal_bytes(LOOK_SEAL, &serde_json::to_vec(&(view, until))?)?,
    );
    Ok(Ok(Look {
        link: format!("{}/open?pass={pass}", own.origin),
        origin: own.origin,
    }))
}

/// Whether a browser of `actor`'s run may stay on a preview at `origin`: previews are still on
/// at that address, and `actor` is still an administrator.
pub(crate) async fn stands(app: &crate::App, actor: &str, origin: &str) -> bool {
    matches!(setting(), Setting::At(own) if own.enabled && own.origin == origin)
        && administrator_generation(app, actor).await.is_some()
}

fn workspace(session: &str) -> PathBuf {
    let root = webagent_configuration::paths::workspaces();
    #[cfg(test)]
    let root = WORKSPACES.with_borrow(|set| set.clone()).unwrap_or(root);
    root.join(session)
}

/// Keeps a new pass, dropping used-up ones and the account's oldest beyond its bound.
fn keep(pass: &str, view: View, now: u64) {
    let Ok(mut passes) = PASSES.lock() else {
        return;
    };
    passes.retain(|_, (_, until)| *until > now);
    let mut own: Vec<(u64, String)> = passes
        .iter()
        .filter(|(_, (kept, _))| kept.user_id == view.user_id)
        .map(|(digest, (_, until))| (*until, digest.clone()))
        .collect();
    own.sort();
    let extra = (own.len() + 1).saturating_sub(PASSES_PER_USER);
    for (_, digest) in own.into_iter().take(extra) {
        passes.remove(&digest);
    }
    passes.insert(crate::digest(&json!(pass)), (view, now + PASS_SECONDS));
}

/// Takes a pass out for good and returns its preview while the pass is still good.
fn take(pass: &str, now: u64) -> Option<View> {
    let (view, until) = PASSES.lock().ok()?.remove(&crate::digest(&json!(pass)))?;
    (until > now).then_some(view)
}

/// The preview an agent's sealed pass holds, once and while the pass is still good.
fn take_look(app: &crate::App, pass: &str, now: u64) -> Option<View> {
    let sealed = hex::decode(pass).ok()?;
    let plain = app.store.codec.unseal_bytes(LOOK_SEAL, &sealed).ok()?;
    let (view, until): (View, u64) = serde_json::from_slice(&plain).ok()?;
    if until <= now {
        return None;
    }
    let mut used = USED.lock().ok()?;
    used.retain(|_, until| *until > now);
    // The digest of the sealed bytes: the same pass in capitals is still the same pass.
    let digest = crate::digest(&json!(hex::encode(&sealed)));
    used.insert(digest, until).is_none().then_some(view)
}

/// The still valid preview this request's cookie holds: sealed by this app, not over its time,
/// and its owner still an administrator with the same sign-in generation.
async fn held(app: &crate::App, headers: &HeaderMap) -> Option<View> {
    let sealed = hex::decode(cookie_value(headers, COOKIE)?).ok()?;
    let plain = app.store.codec.unseal_bytes(SEAL, &sealed).ok()?;
    let view: View = serde_json::from_slice(&plain).ok()?;
    current(app, &view).await.then_some(view)
}

async fn current(app: &crate::App, view: &View) -> bool {
    view.expires > webagent_host_core::now()
        && administrator_generation(app, &view.user_id).await.as_ref() == Some(&view.generation)
}

/// In front of every route: a request to the preview address is answered here and never reaches
/// the app, whatever sign-in it carries. Every other request passes unchanged.
pub(crate) async fn gate(app: crate::App, request: Request, next: Next) -> Response {
    match reached(request.uri(), request.headers()) {
        Ok(None) => return next.run(request).await,
        Ok(Some(own)) if own.enabled => {}
        _ => return answers::sealed(StatusCode::NOT_FOUND.into_response()),
    }
    if request.uri().path() == "/open" && request.method() == Method::GET {
        return enter(&app, request.uri().query().unwrap_or_default()).await;
    }
    let Some(view) = held(&app, request.headers()).await else {
        return answers::ended();
    };
    let web = webagent_webapp::pages::release_web_root();
    #[cfg(test)]
    let web = WEB.with_borrow(|set| set.clone()).unwrap_or(web);
    answers::respond(&web, workspace(&view.session_id), view.variant, request).await
}

/// `GET /open?pass=…` at the preview address: exchange the pass for the preview's cookie.
async fn enter(app: &crate::App, query: &str) -> Response {
    let pass = query.split('&').find_map(|pair| pair.strip_prefix("pass="));
    let now = webagent_host_core::now();
    let view = pass.and_then(|pass| take(pass, now).or_else(|| take_look(app, pass, now)));
    let Some(view) = view else {
        return answers::ended();
    };
    if !current(app, &view).await {
        return answers::ended();
    }
    let sealed = serde_json::to_vec(&view)
        .map_err(anyhow::Error::from)
        .and_then(|plain| app.store.codec.seal_bytes(SEAL, &plain));
    let Ok(sealed) = sealed else {
        return answers::sealed(StatusCode::INTERNAL_SERVER_ERROR.into_response());
    };
    let cookie = format!(
        "{COOKIE}={}; Path=/; Max-Age={VIEW_SECONDS}; HttpOnly; Secure; SameSite=Lax",
        hex::encode(sealed)
    );
    // Clears what an earlier preview left in this browser. A tab of it that is still open can
    // read this preview's files, because all previews share the address (docs/page-previews.md).
    let clear = "\"cache\", \"storage\"".to_owned();
    answers::sealed(
        (
            [
                (header::SET_COOKIE, cookie),
                (header::HeaderName::from_static("clear-site-data"), clear),
            ],
            axum::response::Redirect::to("/app"),
        )
            .into_response(),
    )
}

#[cfg(test)]
#[path = "preview_address_tests.rs"]
mod tests;
