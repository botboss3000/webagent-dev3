//! Root adapter for Browser Control. The person's own browser: device linking, the extension's
//! action queue for calls decided for it, and its sites and consents. The browser inside the app:
//! the calls left for the person's open page (`webagent_browser_relay` hands them out). The server browser:
//! authority for the worker's private browser, the user's vault values and saved site
//! sign-ins for it, and reply attachments for its screenshots. Rules live in `webagent_browser`.
//!
//! The API (extension endpoints) and the loop (tools) are separate processes; both read the
//! shared application store, the same way the harness bridge does. A device belongs to one
//! account and only ever receives that account's actions.
use crate::store::StoreRootExt;
use crate::*;
use axum::{http::HeaderMap, Extension};
use base64::Engine as _;
use tokio_util::sync::CancellationToken;
use webagent_access::personal_reach::PersonalReach;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_accounts_host::group_accounts::GroupAccounts;
use webagent_accounts_host::AccountsStore;
use webagent_browser as rules;
use webagent_browser_relay::change;
use webagent_configuration::digest;
use webagent_person_requests::{close_panel, ended_as, stage_notice, Notice, Outcome};

#[path = "sign_ins.rs"]
mod sign_ins;
pub(crate) use sign_ins::{extension_sign_in, page_sign_in};

/// `{id, user, pending, args, sites, blocked_hosts, state, created, ...}` per queued action,
/// under its user.
const CALLS: &str = "browser_call:";
/// `{id, name, created, secret, last_seen}` per linked device, under its user.
const DEVICES: &str = "browser_device:";
/// `{user, device, source, generation}` keyed by a device secret's digest: the extension
/// endpoints' admission. `source` is the sign-in that linked the device: it ends with it.
const SECRETS: &str = "browser_secret:";
/// `{user, expires, source, generation}` per unused link code, keyed by the code's digest.
const LINKS: &str = "browser_link:";
/// `{id, agent, host, state: "asked"|"allowed", at}` per agent and listed site, in the user's
/// own store: a member's agreement that a shared agent may use that site in their browser (D3).
/// Under `administrator_browser:` because storage routes that namespace to each user's own
/// database; a new prefix would land in the shared application database.
const CONSENTS: &str = "administrator_browser:extension_consent:";
/// Unanswered consent requests one user keeps; asking again drops their oldest.
const LIVE_ASKS: usize = 20;
/// The header the extension sends its version in with every request (D4).
const VERSION_HEADER: &str = "x-webagent-extension";
/// The header the extension sends its own address in: the only page that may frame `/panel`.
const ORIGIN_HEADER: &str = "x-webagent-extension-origin";
/// A random id per run of the browser (the extension's session storage): tab numbers start
/// again after a restart, so tabs a chat opened are tied to the run that opened them.
const BOOT_HEADER: &str = "x-webagent-extension-boot";
/// Unexpired link codes one user may hold; issuing another drops their oldest.
const LIVE_CODES: usize = 3;
/// How often a waiting side re-reads the call document.
const TICK: Duration = Duration::from_millis(250);
/// How often (in [`TICK`]s) a shared-tool action waiting for the extension checks that the chat
/// still uses the own browser.
const RECHECK_TICKS: u32 = 4;

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// The signed-in person: their linked browser and the sites allowed in it are theirs alone.
fn signed_in(identity: &Value) -> Result<&str, ApiError> {
    webagent_app_state::person_only(identity)?;
    identity["_user_id"]
        .as_str()
        .ok_or_else(|| ApiError(StatusCode::UNAUTHORIZED, "Sign in first".into()))
}

/// Issue a one-time code that links the caller's browser extension to this account. The
/// chat panel asks for one whenever the extension reports a different (or no) account, so
/// linking follows whoever is signed in. `linked_user` is only that report. Only a browser
/// sign-in may issue one, and the device it links lasts only as long as that sign-in.
pub(crate) async fn link_code(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(input): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let user = signed_in(&identity)?;
    if input["linked_user"] == user {
        return Ok(Json(json!({"linked":true})));
    }
    let source = identity["_auth_key"]
        .as_str()
        .filter(|key| key.starts_with("auth:"))
        .ok_or_else(|| {
            ApiError(
                StatusCode::FORBIDDEN,
                "Link the browser extension from a signed-in page of this app".into(),
            )
        })?;
    let at = now();
    let _guard = app.gate.lock().await;
    // Expired codes go, and the user keeps at most `LIVE_CODES` codes counting this one.
    let mut own = Vec::new();
    for doc in app.store.list(LINKS).await? {
        let key = doc["key"].as_str().unwrap_or_default().to_owned();
        if doc["expires"].as_u64().unwrap_or(0) < at {
            app.store.delete(&key).await?;
        } else if doc["user"] == user {
            own.push((
                doc["issued"].as_u64().unwrap_or(0),
                doc["expires"].as_u64().unwrap_or(0),
                key,
            ));
        }
    }
    // Oldest first by the user's own issue counter, not the clock: codes issued in the same
    // second share an expiry, and only the counter orders them every time.
    own.sort();
    let issued = own.iter().map(|(n, _, _)| n + 1).max().unwrap_or(0);
    for (_, _, key) in own.iter().take((own.len() + 1).saturating_sub(LIVE_CODES)) {
        app.store.delete(key).await?;
    }
    let code = rules::link_code();
    let key = format!("{LINKS}{}", digest(&json!(code)));
    app.store
        .put(
            &key,
            &json!({"key":key,"user":user,"expires":at + rules::LINK_SECS,"issued":issued,"source":source,
                "generation":identity["generation"]}),
        )
        .await?;
    Ok(Json(json!({"code":code})))
}

/// Trade a link code for this device's own secret, returned once. With `preview: true` the
/// code is only looked at, not used: the extension learns which account it would link to and
/// asks the user first when that is another account than its last one (D1).
pub(crate) async fn link(
    State(app): State<App>,
    Json(input): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let name = input["name"]
        .as_str()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or("Browser");
    if name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Device name: up to 80 characters".into(),
        ));
    }
    let invalid = || {
        ApiError(
            StatusCode::UNAUTHORIZED,
            "Link code is invalid, used or expired".into(),
        )
    };
    let code = input["code"].as_str().ok_or_else(invalid)?;
    let key = format!("{LINKS}{}", digest(&json!(code)));
    let _guard = app.gate.lock().await;
    let pending = app.store.get(&key).await?.ok_or_else(invalid)?;
    if input["preview"] == true {
        if now() > pending["expires"].as_u64().unwrap_or(0) {
            return Err(invalid());
        }
        let user = pending["user"].as_str().ok_or_else(invalid)?;
        let account = app.store.account_by_id(user).await?.ok_or_else(invalid)?;
        return Ok(Json(json!({"user_id":user,"username":account["username"]})));
    }
    // A code works once, even when it has expired.
    app.store.delete(&key).await?;
    if now() > pending["expires"].as_u64().unwrap_or(0) {
        return Err(invalid());
    }
    let user = pending["user"].as_str().ok_or_else(invalid)?;
    let device = Uuid::new_v4().to_string();
    let secret = rules::device_secret();
    let secret_key = digest(&json!(secret));
    app.store
        .put(
            &format!("{SECRETS}{secret_key}"),
            &json!({"user":user,"device":device,"source":pending["source"],
                "generation":pending["generation"]}),
        )
        .await?;
    app.store
        .put(
            &format!("{DEVICES}{user}:{device}"),
            &json!({"id":device,"name":name,"created":now(),"secret":secret_key,"last_seen":now()}),
        )
        .await?;
    Ok(Json(
        json!({"device_id":device,"secret":secret,"user_id":user}),
    ))
}

/// One linked device, admitted by its secret.
struct Device {
    user: String,
    id: String,
    secret_key: String,
}

/// Admits a device by its secret while the sign-in that linked it is live: signing out,
/// changing the password or losing the account ends the device, which is then forgotten.
async fn admit(app: &App, headers: &HeaderMap) -> Result<Device, ApiError> {
    let store = &app.store;
    let unauthorized = |message: &str| ApiError(StatusCode::UNAUTHORIZED, message.into());
    let secret = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|t| (8..=512).contains(&t.len()))
        .ok_or_else(|| unauthorized("Device secret required; link this browser first"))?;
    let secret_key = digest(&json!(secret));
    let admission = store
        .get(&format!("{SECRETS}{secret_key}"))
        .await?
        .ok_or_else(|| unauthorized("Unknown or revoked device; link this browser again"))?;
    let device = Device {
        user: admission["user"].as_str().unwrap_or("").to_owned(),
        id: admission["device"].as_str().unwrap_or("").to_owned(),
        secret_key,
    };
    let live = match admission["source"].as_str() {
        Some(source) => {
            GroupAccounts::of_user(store, &device.user)
                .await?
                .repository()
                .session_reference_live(source, &device.user, &admission["generation"], now())
                .await?
        }
        None => false,
    };
    if !live {
        let _guard = app.gate.lock().await;
        forget(store, &device.user, &device.id, &device.secret_key).await?;
        return Err(unauthorized(
            "This browser's sign-in ended; link this browser again",
        ));
    }
    Ok(device)
}

async fn forget(store: &Store, user: &str, device: &str, secret_key: &str) -> Result<()> {
    store.delete(&format!("{SECRETS}{secret_key}")).await?;
    store.delete(&format!("{DEVICES}{user}:{device}")).await?;
    // Actions it held return to the queue for the user's other devices.
    for mut call in store.list(&format!("{CALLS}{user}:")).await? {
        if call["device"] == device && call["state"] == "offered" {
            let key = format!("{CALLS}{user}:{}", call["id"].as_str().unwrap_or(""));
            call["state"] = json!("pending");
            call["created"] = json!(now());
            store.put(&key, &call).await?;
        }
    }
    Ok(())
}

/// The extension unlinks itself, for example before linking to a different account.
pub(crate) async fn unlink(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let device = admit(&app, &headers).await?;
    let _guard = app.gate.lock().await;
    forget(&app.store, &device.user, &device.id, &device.secret_key).await?;
    Ok(Json(json!({"unlinked":true})))
}

/// How long a call nobody waits for any more is kept before a browser that asks for work removes it.
const STALE_KEPT_SECS: u64 = 60;

/// Long-poll for the user's next open action. It is only offered: the device must
/// acknowledge it before acting.
pub(crate) async fn next(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let device = admit(&app, &headers).await?;
    let deadline = now() + rules::POLL_SECS;
    let device_key = format!("{DEVICES}{}:{}", device.user, device.id);
    let version: Option<String> = headers
        .get(VERSION_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.chars().take(20).collect());
    let origin: Option<String> = headers
        .get(ORIGIN_HEADER)
        .and_then(|v| v.to_str().ok())
        .and_then(rules::extension_origin)
        .map(str::to_owned);
    let boot: Option<String> = headers
        .get(BOOT_HEADER)
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty())
        .map(|v| v.chars().take(64).collect());
    let minimum = rules::limits::Limits::live().min_extension_version;
    let supported = rules::extension_supported(version.as_deref(), minimum);
    loop {
        {
            let _guard = app.gate.lock().await;
            if let Some(mut record) = app.store.get(&device_key).await? {
                record["last_seen"] = json!(now());
                record["version"] = json!(version);
                record["origin"] = json!(origin);
                record["boot"] = json!(boot);
                app.store.put(&device_key, &record).await?;
            }
            // An outdated extension is seen (so the agent can say "update it") but gets no work.
            if !supported {
                let (major, minor, patch) = minimum;
                let app = webagent_configuration::brand::name();
                return Err(ApiError(
                    StatusCode::UPGRADE_REQUIRED,
                    format!("This {app} browser extension is out of date; version {major}.{minor}.{patch} or newer is needed. Download it again from {} and reload it in the browser's extensions page (chrome://extensions in Chrome; in Firefox, install it again).", install_url()),
                ));
            }
            for call in app.store.list(&format!("{CALLS}{}:", device.user)).await? {
                let key = format!(
                    "{CALLS}{}:{}",
                    device.user,
                    call["id"].as_str().unwrap_or("")
                );
                if rules::stale(&call, now()) {
                    // The tool that waits for it says how it ended, and reads it for that first.
                    if rules::stale(&call, now().saturating_sub(STALE_KEPT_SECS)) {
                        app.store.delete(&key).await?;
                    }
                    continue;
                }
                // The browser was closed and opened again, so the tab of this call is gone: nobody
                // can take it any more, and its agent need not wait.
                if rules::pin_lapsed(&call["pin"], &device.id, boot.as_deref()) {
                    let end = |call: &mut Value| {
                        call["state"] = json!("failed");
                        call["error"] = json!(rules::own::NOT_TAKEN);
                        call["kind"] = json!("browser_not_open");
                        call["started"] = json!(false);
                    };
                    change(&app.store, &key, |call| rules::open(call, now()), end).await?;
                    continue;
                }
                if !rules::open(&call, now())
                    || !rules::offered_to(&call, &device.id, boot.as_deref(), version.as_deref())
                {
                    continue;
                }
                let give = |call: &mut Value| {
                    call["state"] = json!("offered");
                    call["offered"] = json!(now());
                    call["device"] = json!(device.id);
                    call["boot"] = json!(boot);
                };
                // The run may have taken it back since the list was read.
                let Some(call) =
                    change(&app.store, &key, |call| rules::open(call, now()), give).await?
                else {
                    continue;
                };
                let mut offered = offer(&call, version.as_deref());
                if let Some(kept) = call["draft"].as_str() {
                    // Its sign-in is not kept with the call; an ended check leaves the app closed.
                    offered["draft_check"] = app.store.get(kept).await?.map_or(
                        Value::Null,
                        |kept| json!({"cookie":kept["cookie"],"host":blocked_hosts().first(),"ends":kept["expires_at"]}),
                    );
                }
                return Ok(Json(json!({"call":offered})));
            }
        }
        if now() >= deadline {
            return Ok(Json(json!({"call":null})));
        }
        tokio::time::sleep(TICK).await;
    }
}

/// What the extension receives for one queued call: the action, the agent's site list and
/// the hosts it must never act on. A call queued before `blocked_hosts` existed gets the app's
/// host now; the extension adds the host it is linked to in any case.
fn offer(call: &Value, version: Option<&str>) -> Value {
    // Decided for the browser that polls, not when the call was queued (`offered_blocked_hosts`).
    let blocked =
        rules::offered_blocked_hosts(call, version).unwrap_or_else(|| json!(blocked_hosts()));
    json!({"id":call["id"],"args":call["args"],"sites":call["sites"],
        "blocked_hosts":blocked,"blocked_sites":call["blocked_sites"],"consent":call["consent"],"session":call["session"],
        "look":call["look"],"confined":call["confined"] == true})
}

fn call_id(input: &Value) -> Result<&str, ApiError> {
    input["id"]
        .as_str()
        .filter(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, "Call id required".into()))
}

/// Take an offered action before running it, so each action runs on exactly one device.
pub(crate) async fn ack(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let device = admit(&app, &headers).await?;
    let key = format!("{CALLS}{}:{}", device.user, call_id(&input)?);
    let _guard = app.gate.lock().await;
    // Asked again by the browser that already has it: its first answer was lost on the way.
    let has =
        |c: &Value| c["state"] == "claimed" && c["cancelled"] != true && !rules::stale(c, now());
    let mine = |c: &Value| {
        c["device"] == device.id.as_str()
            && (has(c) || (c["state"] == "offered" && !rules::open(c, now())))
    };
    let take = |c: &mut Value| {
        if c["state"] == "offered" {
            c["state"] = json!("claimed");
            c["claimed"] = json!(now());
        }
    };
    change(&app.store, &key, mine, take).await?.ok_or_else(|| {
        ApiError(
            StatusCode::CONFLICT,
            "Action is no longer offered to this device".into(),
        )
    })?;
    Ok(Json(json!({"acknowledged":true})))
}

/// Accept the outcome of an acknowledged action: `output` (any JSON, at most 200 KB) or
/// an `error`. `started` says whether a failed action may already have touched the page.
pub(crate) async fn result(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let device = admit(&app, &headers).await?;
    let id = call_id(&input)?;
    let outcome = match input["error"].as_str() {
        Some(error) => json!({
            "state":"failed","error":error.chars().take(500).collect::<String>(),
            "started":input["started"] == true,"kind":rules::own::trouble(&input["kind"]),
        }),
        None if serde_json::to_vec(&input["output"]).map_or(0, |b| b.len()) > 200_000 => {
            return Err(ApiError(
                StatusCode::PAYLOAD_TOO_LARGE,
                "Result over 200 KB; return less".into(),
            ))
        }
        None => json!({"state":"replied","output":input["output"]}),
    };
    let key = format!("{CALLS}{}:{id}", device.user);
    let _guard = app.gate.lock().await;
    let mine = |c: &Value| c["state"] == "claimed" && c["device"] == device.id.as_str();
    let end = |c: &mut Value| {
        for (field, value) in outcome.as_object().into_iter().flatten() {
            c[field] = value.clone();
        }
    };
    change(&app.store, &key, mine, end).await?.ok_or_else(|| {
        ApiError(
            StatusCode::NOT_FOUND,
            "Action not waiting for a result".into(),
        )
    })?;
    Ok(Json(json!({"accepted":true})))
}

/// The chat for the extension's side panel. The page itself is public code; what is decided here
/// is who may frame it: only an extension install linked to the signed-in caller, while the
/// sign-in that linked it is live. Everyone else, websites included, gets `'none'`.
pub(crate) async fn panel(
    State(app): State<App>,
    identity: Option<Extension<Value>>,
    axum::extract::Query(args): axum::extract::Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let origin = args.get("origin").map_or("", String::as_str);
    let framer = panel_framer(&app.store, identity.as_ref().map(|Extension(i)| i), origin).await?;
    let html = webagent_webapp::pages::web_page("panel/panel.html")
        .await
        .map_err(|_| ApiError(StatusCode::NOT_FOUND, "Chat panel unavailable".into()))?;
    let policy = format!("default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' data: blob:; connect-src 'self'; frame-ancestors {framer}; base-uri 'self'; form-action 'self'");
    let mut response = axum::response::Html(html).into_response();
    response.headers_mut().insert(
        "content-security-policy",
        policy
            .parse()
            .map_err(|_| ApiError(StatusCode::BAD_REQUEST, "Invalid origin".into()))?,
    );
    Ok(response)
}

/// The one page the caller's panel may be framed by, or `'none'`.
async fn panel_framer<'a>(
    store: &Store,
    identity: Option<&Value>,
    origin: &'a str,
) -> Result<&'a str> {
    let user = identity.and_then(|identity| identity["_user_id"].as_str());
    Ok(match (user, rules::extension_origin(origin)) {
        (Some(user), Some(origin)) if own_extension(store, user, origin).await? => origin,
        _ => "'none'",
    })
}

/// Whether `origin` is an extension linked to `user` whose linking sign-in is still live.
async fn own_extension(store: &Store, user: &str, origin: &str) -> Result<bool> {
    for device in store.list(&format!("{DEVICES}{user}:")).await? {
        if device["origin"] != origin {
            continue;
        }
        let secret = device["secret"].as_str().unwrap_or_default();
        let Some(admission) = store.get(&format!("{SECRETS}{secret}")).await? else {
            continue;
        };
        let Some(source) = admission["source"].as_str() else {
            continue;
        };
        if admission["user"] == user
            && GroupAccounts::of_user(store, user)
                .await?
                .repository()
                .session_reference_live(source, user, &admission["generation"], now())
                .await?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The caller's linked browsers.
pub(crate) async fn devices(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
) -> Result<Json<Value>, ApiError> {
    let user = signed_in(&identity)?;
    Ok(Json(
        json!({"devices":device_list(&app.store, user).await?}),
    ))
}

/// Revoke one of the caller's linked browsers.
pub(crate) async fn revoke(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(device): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user = signed_in(&identity)?;
    let _guard = app.gate.lock().await;
    let record = app
        .store
        .get(&format!("{DEVICES}{user}:{device}"))
        .await?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Device not found".into()))?;
    forget(
        &app.store,
        user,
        &device,
        record["secret"].as_str().unwrap_or(""),
    )
    .await?;
    Ok(Json(json!({"revoked":true})))
}

async fn device_list(store: &Store, user: &str) -> Result<Vec<Value>> {
    let at = now();
    let minimum = rules::limits::Limits::live().min_extension_version;
    Ok(store
        .list(&format!("{DEVICES}{user}:"))
        .await?
        .into_iter()
        .map(|d| {
            let online = rules::recently_seen(d["last_seen"].as_u64(), at);
            let outdated = !rules::extension_supported(d["version"].as_str(), minimum);
            json!({"id":d["id"],"name":d["name"],"created":d["created"],"last_seen":d["last_seen"],
                "online":online,"version":d["version"],"outdated":outdated})
        })
        .collect())
}

fn consent_key(agent: &str, site: &str) -> String {
    format!("{CONSENTS}{}", digest(&json!([agent, site])))
}

/// Whether `user` must agree to each site before `agent` acts in their own browser (D3): yes
/// unless they own the agent. An operator the owner appointed still agrees, since only the
/// person can open their browser to a site. Unreadable access fails the call.
async fn needs_consent(store: &Store, user: &str, agent: &str) -> Result<bool> {
    let access = store.live_access(user, agent).await?;
    Ok(access.agent_owner_id != user)
}

/// Whether `user` may change `agent`'s list of sites: its owner or an operator they appointed.
/// Unreadable access fails the call.
async fn may_edit_sites(store: &Store, user: &str, agent: &str) -> Result<bool> {
    let access = store.live_access(user, agent).await?;
    Ok(access.agent_owner_id == user || access.agent_administrator)
}

/// The entries of `sites` that `store`'s user agreed `agent` may use. Where any site is allowed
/// they agreed to websites by name, so those are all of them.
async fn agreed_sites(store: &Store, agent: &str, sites: &[String]) -> Result<Vec<String>> {
    if rules::any_site(sites) {
        let agreed = store.list(CONSENTS).await?.into_iter();
        return Ok(agreed
            .filter(|c| c["agent"] == agent && c["state"] == "allowed")
            .filter_map(|c| c["host"].as_str().map(str::to_owned))
            .collect());
    }
    let mut agreed = Vec::new();
    for site in sites {
        if store
            .get(&consent_key(agent, site))
            .await?
            .is_some_and(|c| c["state"] == "allowed")
        {
            agreed.push(site.clone());
        }
    }
    Ok(agreed)
}

/// Record that `agent` asked to use `site`, for the user to allow on the Linked browsers list.
async fn ask(store: &Store, agent: &str, site: &str) -> Result<()> {
    let key = consent_key(agent, site);
    if store.get(&key).await?.is_some() {
        return Ok(());
    }
    let mut asked: Vec<(u64, String)> = store
        .list(CONSENTS)
        .await?
        .into_iter()
        .filter(|c| c["state"] == "asked")
        .map(|c| {
            let id = c["id"].as_str().unwrap_or_default();
            (c["at"].as_u64().unwrap_or(0), format!("{CONSENTS}{id}"))
        })
        .collect();
    asked.sort();
    for (_, old) in asked
        .iter()
        .take((asked.len() + 1).saturating_sub(LIVE_ASKS))
    {
        store.delete(old).await?;
    }
    store
        .put(
            &key,
            &json!({"id":digest(&json!([agent, site])),"agent":agent,"host":site,"state":"asked","at":now()}),
        )
        .await
}

/// The caller's site agreements for shared agents, allowed and asked (D3).
pub(crate) async fn consents(Extension(app): Extension<App>) -> Result<Json<Value>, ApiError> {
    let mut rows: Vec<Value> = app
        .store
        .list(CONSENTS)
        .await?
        .into_iter()
        .map(|c| json!({"id":c["id"],"agent_id":c["agent"],"host":c["host"],"state":c["state"],"at":c["at"]}))
        .collect();
    rows.sort_by_key(|row| std::cmp::Reverse(row["at"].as_u64().unwrap_or(0)));
    Ok(Json(json!({"consents":rows})))
}

/// The caller's agreement `id`, after checking the sign-in may change settings.
async fn own_consent(app: &App, id: &str) -> Result<(String, Value), ApiError> {
    app.person_only()?;
    // The request's identity, set by the sign-in middleware; none means refused.
    if !app
        .identity
        .as_deref()
        .is_some_and(crate::access::identity::Identity::may_change_settings)
    {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Change site agreements from your own sign-in".into(),
        ));
    }
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Agreement id required".into(),
        ));
    }
    let key = format!("{CONSENTS}{id}");
    let record = app
        .store
        .get(&key)
        .await?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Site agreement not found".into()))?;
    Ok((key, record))
}

/// Allow a site a shared agent asked for; it may then act there in the caller's browser.
pub(crate) async fn allow_consent(
    Extension(app): Extension<App>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let (key, mut record) = own_consent(&app, &id).await?;
    record["state"] = json!("allowed");
    record["at"] = json!(now());
    app.store.put(&key, &record).await?;
    Ok(Json(json!({"allowed":true})))
}

/// Take back an agreement, or decline a request: the agent's next action there is refused.
pub(crate) async fn remove_consent(
    Extension(app): Extension<App>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let (key, _) = own_consent(&app, &id).await?;
    app.store.delete(&key).await?;
    Ok(Json(json!({"removed":true})))
}

pub(crate) fn owns(name: &str) -> bool {
    rules::TOOLS.contains(&name)
}

/// The hosts the extension never acts on: this app's own host (BROWSER-5).
fn blocked_hosts() -> Vec<String> {
    rules::blocked_hosts(&webagent_webapp::pages::public_origin())
}

/// The agent's sites in the person's own browser: Browser Control's allow and block lists
/// (`rules::own_sites`). The allowed entries refused whatever the settings say (the app itself,
/// loopback, private and Tailscale hosts, IP literals) are kept apart. Settings left by the
/// retired Browser Extension ability are never read.
fn agent_sites(visibility: &Value, any: bool) -> rules::OwnSites {
    rules::own_sites(
        &visibility["settings"][rules::SERVER_ABILITY],
        &blocked_hosts(),
        any,
    )
}

/// Whether `user` may be taken to any public website by `agent`, whose Browser Control settings
/// are in `visibility`: Unrestricted is on and they are no visitor. Unreadable access fails the
/// call.
async fn any_site(store: &Store, user: &str, agent: &str, visibility: &Value) -> Result<bool> {
    let settings = &visibility["settings"][rules::SERVER_ABILITY];
    if !rules::unrestricted(settings, false) {
        return Ok(false);
    }
    let access = store.live_access(user, agent).await?;
    let guest = access.principal.role == webagent_access::Role::Guest;
    Ok(rules::unrestricted(settings, guest))
}

/// The allow list `site` is judged by when an agent asks for it: the list as it is, and for a
/// person of an unrestricted agent (`any`) every website, but not the app's own or a private
/// address, which is still asked for by name.
fn asked_against(mut allow: Vec<String>, site: &str, any: bool) -> Vec<String> {
    if any && rules::forbidden_host(site, &blocked_hosts()).is_none() {
        allow.insert(0, rules::ANY_SITE.to_owned());
    }
    allow
}

/// The agent's name and saved widget colours for what lies over the website while it works, or null when
/// they cannot be read: the look is decoration and never holds up an action.
async fn agent_look(app: &App, agent: &str) -> Value {
    read_look(app, agent).await.unwrap_or_default()
}

async fn read_look(app: &App, agent: &str) -> Result<Value> {
    use webagent_chat::agent_config as overlays;
    use webagent_webapp::web_config;
    let store = app.store.for_agent(agent).await?;
    let (name, color): (String, String) =
        sqlx::query_as("SELECT name,avatar_color FROM agents WHERE id=?")
            .bind(agent)
            .fetch_one(&store.agent_pool)
            .await?;
    let widget = async {
        let loaded = web_config::load_live()?;
        let stored =
            overlays::read(&store.agent_pool, &store, agent, overlays::WEB_DOCUMENT).await?;
        let resolve = |overlay: &Value| -> Result<Value> {
            Ok(
                web_config::resolve_file(&loaded.base, "chat-widget.json", "widget", overlay)
                    .map_err(|error| anyhow::anyhow!("{error}"))?
                    .map_or(Value::Null, |found| found.document),
            )
        };
        let shipped = resolve(&json!({}))?;
        // An overlay the files no longer accept is ignored, as in the widget itself.
        let own = match web_config::check(&loaded.base, &stored["overlay"]) {
            Ok(_) => resolve(&stored["overlay"])?,
            Err(_) => shipped.clone(),
        };
        anyhow::Ok((own, shipped))
    };
    let (own, shipped) = widget.await.unwrap_or_default();
    Ok(rules::look(&name, &color, &own, &shipped))
}

fn install_url() -> String {
    format!(
        "{}/web/browser-extension/install.html",
        webagent_webapp::pages::public_origin()
    )
}

/// The longest lease one Browser Control call gets; the worker accepts at most ten minutes.
const SERVER_LEASE_SECS: u64 = 600;

/// The record of this session's signed-in browser: its sign-in cookie and session end.
pub(crate) fn signed_key(sid: &str) -> String {
    format!("administrator_browser:{sid}")
}

/// The record of this session's test-account browser (Diagnostics `test_login`): the test
/// account, its sign-in cookie, the run it belongs to and its end. The cookie goes only to
/// the worker's browser; it is never returned to the model, logged or put in a run record.
fn persona_key(sid: &str) -> String {
    format!("test_persona_browser:{sid}")
}

/// Set while `test_login` writes this session's test sign-in: `{run_id, at}`. A browser call of
/// the same run sent in the same step waits for the sign-in instead of opening as the caller.
fn persona_pending_key(sid: &str) -> String {
    format!("test_persona_pending:{sid}")
}

/// How long a browser call waits for a test sign-in its own run is still writing.
const PERSONA_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Ends this session's test-account sign-in, if any.
async fn end_persona(app: &App, sid: &str) -> Result<()> {
    if let Some(old) = app.store.get(&persona_key(sid)).await? {
        if let Some(token) = old["cookie"].as_str() {
            app.store.accounts_repository().logout(token).await?;
        }
        app.store.delete(&persona_key(sid)).await?;
    }
    Ok(())
}

/// Diagnostics `test_login`: signs this session's Browser Control browser in as `tier`'s
/// test account for run `run_id` of administrator `actor`. The caller (the Diagnostics
/// request handler) has checked administrator authority. The anonymous tier gets a fresh
/// test visitor each time. Returns what the agent may see: never the cookie.
pub(crate) async fn test_persona_sign_in(
    app: &App,
    actor: &str,
    sid: &str,
    run_id: &str,
    tier: &str,
) -> Result<Value> {
    use crate::access::Role;
    let policy = app.store.read_access_policy()?;
    if policy["tiers"].get(tier).is_none() {
        let names: Vec<&String> = policy["tiers"]
            .as_object()
            .map(|tiers| tiers.keys().collect())
            .unwrap_or_default();
        anyhow::bail!("Unknown account tier {tier:?}; tiers: {names:?}");
    }
    let role = Role::for_tier(tier);
    if role == Role::Administrator {
        anyhow::bail!("Test accounts never use the administrator tier");
    }
    // The sign-in ends with this run, so the run must be this session's, running, in the
    // caller's own store (an administrator's own chat).
    let store = app.store.for_user(actor).await?;
    let status: Option<String> =
        sqlx::query_scalar("SELECT status FROM run_index WHERE id=? AND session_id=?")
            .bind(run_id)
            .bind(sid)
            .fetch_optional(&store.pool)
            .await?;
    if !status.is_some_and(|status| !webagent_engine::runtime::failure::terminal(&status)) {
        anyhow::bail!("test_login works only during a turn of your own chat");
    }
    app.store
        .put(
            &persona_pending_key(sid),
            &json!({"run_id": run_id, "at": now()}),
        )
        .await?;
    let signed = persona_write(app, actor, sid, run_id, tier, role).await;
    app.store.delete(&persona_pending_key(sid)).await?;
    signed
}

/// The rest of [`test_persona_sign_in`], while its pending marker is set.
async fn persona_write(
    app: &App,
    actor: &str,
    sid: &str,
    run_id: &str,
    tier: &str,
    role: crate::access::Role,
) -> Result<Value> {
    use crate::access::Role;
    let accounts = app.store.accounts_repository();
    let account = if role == Role::Guest {
        accounts
            .create_test_guest_account(crate::access::initial_guest_access())
            .await?
    } else {
        accounts
            .ensure_test_account(tier, "user")
            .await?
            .ok_or_else(|| {
                anyhow!(
                "The reserved name {} belongs to another account; no test account for this tier",
                webagent_accounts::test_username(tier)
            )
            })?
    };
    let user = account["user_id"]
        .as_str()
        .ok_or_else(|| anyhow!("Test account unavailable"))?
        .to_owned();
    // A test account works on its own test agent, never a real person's agent; the anonymous
    // tier's fresh guest cannot own agents.
    let agent = if role == Role::Guest {
        None
    } else {
        Some(crate::agents_api::ensure_test_agent(app, &user).await?)
    };
    let limits = webagent_accounts::TestAccountLimits::live();
    let _guard = app.gate.lock().await;
    end_persona(app, sid).await?;
    let session = accounts
        .issue_test_persona_session(
            &user,
            now(),
            limits.sign_in_minutes * 60,
            webagent_accounts::TestPersonaBinding {
                creator_user_id: actor,
                creator_session_id: sid,
                creator_run_id: run_id,
            },
        )
        .await?;
    app.store
        .put(
            &persona_key(sid),
            &json!({"user_id":user,"cookie":session.token,"expires_at":session.expires,
                "generation":account["generation"],"run_id":run_id,"tier":tier}),
        )
        .await?;
    Ok(json!({
        "signed_in_as": account["username"],
        "user_id": user,
        "tier": tier,
        "test_agent_id": agent,
        "expires_at": session.expires,
        "browser": "Browser Control navigations to the app now open it as this test account until this turn ends, the browser leaves the app, or the sign-in expires. The sign-in itself is never shown."
    }))
}

/// Signs out the chat's signed-in browser, if it has one.
async fn end_sign_in(app: &App, sid: &str) -> Result<()> {
    if let Some(old) = app.store.get(&signed_key(sid)).await? {
        if let Some(token) = old["cookie"].as_str() {
            GroupAccounts::of_cookie(&app.store, token)
                .await?
                .repository()
                .logout(token)
                .await?;
        }
        app.store.delete(&signed_key(sid)).await?;
    }
    Ok(())
}

/// A new signed-in browser session for the caller, signing out any earlier one. With `draft`,
/// the run that checks its own draft, it is that run's view-only draft sign-in.
pub(crate) async fn sign_in(
    host: &tools::native_host::Host<'_>,
    app: &App,
    sid: &str,
    account: &Value,
    agent: &str,
    draft: Option<&str>,
) -> Result<Value> {
    use tools::native::NativeHost;
    let user = host.actor();
    end_sign_in(app, sid).await?;
    let generation = account["generation"]
        .as_str()
        .ok_or_else(|| anyhow!("Caller unavailable"))?;
    let group = GroupAccounts::of_user(&app.store, user).await?;
    let accounts = group.repository();
    let own = [sid.to_owned()];
    let binding = webagent_accounts::AgentBrowserBinding {
        agent_id: agent,
        allowed_session_ids: &own,
    };
    let session = match draft {
        Some(run) => {
            accounts
                .issue_draft_browser_session(
                    user,
                    generation,
                    now(),
                    rules::SIGN_IN_SECS,
                    binding,
                    run,
                )
                .await?
        }
        None => {
            accounts
                .issue_trusted_browser_session(
                    user,
                    generation,
                    now(),
                    "Browser Control signed-in browser",
                    rules::SIGN_IN_SECS,
                    binding,
                )
                .await?
        }
    };
    let mut authority = json!({"session_id":sid,"user_id":user,"cookie":session.token,
        "expires_at":session.expires,"generation":generation,
        "agent_id":agent,"allowed_session_ids":[sid]});
    if let Some(run) = draft {
        authority["draft"] = json!(run);
    }
    app.store.put(&signed_key(sid), &authority).await?;
    Ok(authority)
}

/// The authority for this session's private browser. A navigation to this app signs in as the
/// caller when `browser-pages.json` and the agent's setting both allow it; other calls keep a
/// valid signed-in session, renewed near its end. Turning sign-in off signs the next call out.
/// A navigation anywhere else signs out, so the next browser carries the agent's site lists.
pub(crate) async fn server_authority(
    host: &tools::native_host::Host<'_>,
    app: &App,
    sid: &str,
    run_id: &str,
    args: &Value,
) -> Result<Value> {
    use tools::native::NativeHost;
    let user = host.actor().to_owned();
    let (_, visibility, state) = host.ability_controls(sid).await?;
    let settings = &visibility["settings"][rules::SERVER_ABILITY];
    let list = |key: &str| rules::server_sites(settings[key].as_str().unwrap_or(""));
    // Only the agent's saved sites open, plus sites approved for this conversation while
    // `request_site` is still on for it; both are read on every call, so a change applies at
    // the next browser call. An empty list opens nothing.
    let agent = host.session_agent_id(sid).await?;
    let mut allow = list("allow_sites");
    if any_site(&app.store, &user, &agent, &visibility).await? {
        allow.truncate(rules::SERVER_SITES_MAX - 1);
        allow.insert(0, rules::ANY_SITE.to_owned());
    }
    let block = list("block_sites");
    if host
        .tool_gate("request_site", &visibility, &state, &json!([]))
        .1
    {
        let store = app.store.for_user(&user).await?;
        for site in once_sites(&store, sid, &agent).await? {
            if !allow.contains(&site) && allow.len() < rules::SERVER_SITES_MAX {
                allow.push(site);
            }
        }
    }
    let origin = webagent_webapp::pages::public_origin();
    // On another owner's agent the app opens signed out at most, and a sign-in this chat saved
    // earlier ends below.
    let app_allowed = app_may_sign_in(host, sid, &origin, &allow, &block).await?;
    if app_allowed {
        if let Some(authority) = persona_authority(host, app, sid, run_id, args).await? {
            return Ok(authority);
        }
    }
    let account = app
        .store
        .account_by_id(&user)
        .await?
        .ok_or_else(|| anyhow!("Caller unavailable"))?;
    // A script signs in, or out, as its first navigate step would on its own.
    let first_navigate = (args["action"] == "script")
        .then(|| {
            args["steps"]
                .as_array()?
                .iter()
                .find(|step| step["action"] == "navigate")
                .cloned()
        })
        .flatten();
    let args = first_navigate.as_ref().unwrap_or(args);
    let navigating = args["action"] == "navigate";
    // Signing in needs the app-wide switch too; the signed-in browser carries its page rules.
    let pages = rules::pages::Pages::live();
    // One sign-in at a time, so parallel calls share a session instead of revoking each other's.
    let _guard = app.gate.lock().await;
    let saved = app.store.get(&signed_key(sid)).await?;
    // A draft check has its own view-only sign-in, for administrators (the broker then decides
    // whether the task is this chat's). It stays for the run until it ends or the agent goes
    // back to the release; an ordinary sign-in never becomes one.
    let draft = match args["preview_task"].as_str() {
        Some("") => false,
        Some(_) => navigating && crate::access::require_administrator(&account).is_ok(),
        None => saved.as_ref().is_some_and(|signed| {
            signed["draft"] == run_id && signed["expires_at"].as_u64().unwrap_or(0) > now() + 5
        }),
    };
    let stale_draft = !draft
        && saved
            .as_ref()
            .is_some_and(|signed| signed["draft"].is_string());
    let renew = if draft && args["preview_task"].is_null() {
        5
    } else {
        rules::RENEW_SECS
    };
    let saved = saved.filter(|signed| {
        signed["draft"].as_str() == draft.then_some(run_id)
            && signed["user_id"] == user.as_str()
            && signed["generation"] == account["generation"]
            && signed["expires_at"].as_u64().unwrap_or(0) > now() + 5
    });
    if app_allowed
        && pages.sign_in_app
        && (rules::signs_in(args, &origin, &settings[rules::SIGN_IN_SETTING])
            || (!navigating && saved.is_some()))
    {
        let mut authority = match saved {
            Some(signed) if signed["expires_at"].as_u64().unwrap_or(0) > now() + renew => signed,
            _ => sign_in(host, app, sid, &account, &agent, draft.then_some(run_id)).await?,
        };
        let end = authority["expires_at"].as_u64().unwrap_or(0);
        authority["expires_at"] = json!(end.min(now() + SERVER_LEASE_SECS));
        authority["pages"] = if draft {
            rules::pages::Pages::draft_check().authority()
        } else {
            pages.authority()
        };
        return Ok(authority);
    }
    if navigating || stale_draft || !pages.sign_in_app || !app_allowed {
        end_sign_in(app, sid).await?;
    }
    Ok(json!({
        "session_id": sid,
        "user_id": user,
        "agent_id": agent,
        "generation": account["generation"],
        "expires_at": now() + SERVER_LEASE_SECS,
        "allowed_session_ids": [sid],
        "sites": {"allow": allow, "block": block},
    }))
}

/// Whether chat `sid`'s server browser may be signed in to the app at `origin`: the app's own
/// address follows the site rule (allowed by name, not blocked), and PERSONAL-REACH: a browser signed
/// in to the app reaches all the person's chats and agents, so only the person's own agents and
/// the app's sign it in.
pub(crate) async fn app_may_sign_in(
    host: &tools::native_host::Host<'_>,
    sid: &str,
    origin: &str,
    allow: &[String],
    block: &[String],
) -> Result<bool> {
    let listed = rules::server_sites(origin).first().is_some_and(|app_host| {
        rules::site_standing(app_host, &rules::named_sites(allow), block)
            == rules::SiteStanding::Allowed
    });
    Ok(listed && tools::native::personal_reach(host, sid).await?.0.all())
}

/// The test-account browser's authority while its sign-in belongs to this run, is unexpired
/// and the call stays on the app; otherwise the sign-in ends here and `None` falls through
/// to the ordinary signed-in or signed-out authority.
async fn persona_authority(
    host: &tools::native_host::Host<'_>,
    app: &App,
    sid: &str,
    run_id: &str,
    args: &Value,
) -> Result<Option<Value>> {
    use tools::native::NativeHost;
    // A test_login of this run sent in the same step may still be writing its sign-in: wait
    // for it rather than open the app as the caller or end the run's new sign-in early. The
    // step's calls are in the run record (`batch`), so the wait holds whichever call starts
    // first; the pending marker covers a sign-in already being written.
    let deadline = std::time::Instant::now() + PERSONA_WAIT;
    let store = app.store.for_user(host.actor()).await?;
    let mut persona = app.store.get(&persona_key(sid)).await?;
    while persona.as_ref().is_none_or(|p| p["run_id"] != run_id)
        && std::time::Instant::now() < deadline
        && (app
            .store
            .get(&persona_pending_key(sid))
            .await?
            .is_some_and(|pending| {
                pending["run_id"] == run_id && pending["at"].as_u64().unwrap_or(0) + 30 > now()
            })
            || store
                .get(&format!("run:{run_id}"))
                .await?
                .is_some_and(|run| login_in_step(&run)))
    {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        persona = app.store.get(&persona_key(sid)).await?;
    }
    let Some(persona) = persona else {
        return Ok(None);
    };
    let origin = webagent_webapp::pages::public_origin();
    let first_navigate = (args["action"] == "script")
        .then(|| {
            args["steps"]
                .as_array()?
                .iter()
                .find(|step| step["action"] == "navigate")
                .cloned()
        })
        .flatten();
    let args = first_navigate.as_ref().unwrap_or(args);
    let stays = args["action"] != "navigate" || rules::signs_in(args, &origin, &json!(true));
    let ended = persona_ended(&persona, run_id, now());
    if ended.is_some() || !stays {
        let _guard = app.gate.lock().await;
        end_persona(app, sid).await?;
        // A test login that lapsed while the browser stays on the app never falls back to
        // the caller's own sign-in: that would run the test as the caller (an administrator).
        if let (Some(reason), true) = (ended, stays) {
            anyhow::bail!(
                "The test sign-in ({}) {reason}, so the browser was not opened; call test_login again in this turn before using the app",
                persona["tier"].as_str().unwrap_or("test account")
            );
        }
        return Ok(None);
    }
    let end = persona["expires_at"].as_u64().unwrap_or(0);
    // The chat's own caller owns the browser folder; the cookie signs in as the test account.
    Ok(Some(json!({
        "session_id": sid,
        "user_id": host.actor(),
        "signed_in_as": persona["user_id"],
        "agent_id": host.session_agent_id(sid).await?,
        "cookie": persona["cookie"],
        "generation": persona["generation"],
        "expires_at": end.min(now() + SERVER_LEASE_SECS),
        "allowed_session_ids": [sid],
        "pages": rules::pages::Pages::test_persona().authority(),
    })))
}

/// A saved site sign-in's id, its key in its user's store after [`rules::SITE_PREFIX`]. On
/// another owner's agent (a limited reach) the id also names that owner, so what that owner's
/// agents save and renew never replaces or reaches the sign-ins of the person's own agents and
/// the app's agents, nor theirs it (PERSONAL-REACH).
fn site_id(origin: &str, reach: &PersonalReach) -> String {
    match reach {
        PersonalReach::All => digest(&json!(origin)),
        PersonalReach::Owner(owner) => digest(&json!([owner, origin])),
    }
}

/// A saved site sign-in's key in its user's store (see [`site_id`]).
fn site_key(origin: &str, reach: &PersonalReach) -> String {
    format!("{}{}", rules::SITE_PREFIX, site_id(origin, reach))
}

/// The caller's vault entries `names`, as the worker types them: `{name: {value, origin}}`.
/// With `origin`, only entries for that site; entries without a site are never typed, nor
/// entries outside `reach` (PERSONAL-REACH).
async fn vault_values(
    store: &Store,
    names: &[String],
    origin: Option<&str>,
    reach: &PersonalReach,
) -> Result<Value> {
    let mut values = serde_json::Map::new();
    for name in names
        .iter()
        .filter(|name| webagent_native_tools::vault::valid_name(name))
    {
        let Some(entry) = store
            .get(&format!("core_vault:{name}"))
            .await?
            .filter(|entry| reach.admits(entry["owner"].as_str()))
        else {
            continue;
        };
        let (Some(value), Some(site)) = (entry["value"].as_str(), entry["origin"].as_str()) else {
            continue;
        };
        if origin.is_none_or(|origin| origin == site) {
            let mut typed = json!({"value":value,"origin":site});
            // A password the person typed in the app's browser goes nowhere a page could show it.
            if entry["purpose"] == rules::sign_ins::PURPOSE && name.ends_with("_password") {
                typed["password_only"] = json!(true);
            }
            values.insert(name.clone(), typed);
        }
    }
    Ok(Value::Object(values))
}

/// The caller's saved site sign-ins, without their cookies.
pub(crate) async fn sites(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
) -> Result<Json<Value>, ApiError> {
    let store = app.store.for_user(signed_in(&identity)?).await?;
    let sites: Vec<Value> = store
        .list(rules::SITE_PREFIX)
        .await?
        .iter()
        .filter_map(|site| {
            let origin = site["origin"].as_str()?;
            // Sign-ins saved before ids were recorded are keyed by their site alone.
            let own = digest(&json!(origin));
            let id = site["id"].as_str().unwrap_or(&own);
            Some(json!({"id":id,"origin":origin,"saved_at":site["saved_at"],
                "last_used":site["last_used"],"status":site["status"],"vault":site["vault"],
                "other_owner":id != own,"saved_in":rules::sign_ins::saved_in(site),
                "steps":site["steps"].as_array().map_or(0, Vec::len)}))
        })
        .collect();
    Ok(Json(json!({"sites":sites})))
}

/// Delete one of the caller's saved site sign-ins, with the vault entries its card made; others stay.
pub(crate) async fn forget_site(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ApiError(StatusCode::BAD_REQUEST, "Site id required".into()));
    }
    let store = app.store.for_user(signed_in(&identity)?).await?;
    if !sign_ins::forget(&store, &id).await? {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            "Saved sign-in not found".into(),
        ));
    }
    Ok(Json(json!({"removed":true})))
}

/// What the worker's answer `output` to one browser call does to saved site sign-ins, and the
/// result the model then sees. A sign-in to save arrives as an object and is saved under
/// `reach`; a saved sign-in the call opened (`site`) gets its renewed cookies and its status
/// written back under the same key. A text `site_login` is a report on the opened one and is
/// left in the result.
async fn settle_sign_in(
    store: &Store,
    args: &Value,
    mut output: Value,
    site: Option<(String, Value)>,
    reach: &PersonalReach,
    owner: &str,
) -> Result<Value> {
    // Renewed cookies of a saved sign-in are for its record only: the model never sees them,
    // whether or not they are written back below.
    let renewed_cookies = output
        .as_object_mut()
        .and_then(|o| o.remove("site_cookies"));
    // A sign-in to save arrives as an object; on navigate the worker reports how a saved one
    // went as text ("restored", "signed_in_again", "expired"), which only updates its record.
    if output["site_login"].is_object() {
        let login = output
            .as_object_mut()
            .and_then(|o| o.remove("site_login"))
            .unwrap_or_default();
        let refused = save_site(store, args, &login, reach, owner).await?;
        if refused.is_null() {
            output["saved"] = json!(true);
        } else {
            output = refused;
        }
    }
    // PERSONAL-REACH: renewed cookies go back only into the record they came from, under this
    // reach's key, so a sign-in renewed through one owner's agent never reaches another
    // owner's agents.
    if let Some((origin, record)) = site {
        let status = match (output["site_login"].as_str(), output["error_kind"].as_str()) {
            (Some("expired"), _) => Some("expired"),
            (Some(_), _) => Some("signed_in"),
            (_, Some("signin_failed")) => Some("failed"),
            _ => None,
        };
        // The person may have removed or replaced it while the page was open: then it stays so.
        let same = |now: &Value| {
            ["saved_at", "version"]
                .iter()
                .all(|field| now[*field] == record[*field])
        };
        let change = |kept: Option<Value>| match kept {
            Some(mut kept) if same(&kept) => {
                if let Some(cookies) = renewed_cookies {
                    kept["cookies"] = cookies;
                }
                if let Some(status) = status {
                    kept["status"] = json!(status);
                }
                kept["last_used"] = json!(now());
                (Some(kept), ())
            }
            other => (other, ()),
        };
        store.update(&site_key(&origin, reach), change).await?;
    }
    Ok(output)
}

/// Keep the sign-in the worker returned from an approved `save_login`, in the caller's store,
/// under `reach`'s key with the owner of the agent that saved it (PERSONAL-REACH, see
/// [`site_id`]). A saved sign-in outside `reach` is never replaced.
async fn save_site(
    store: &Store,
    args: &Value,
    login: &Value,
    reach: &PersonalReach,
    owner: &str,
) -> Result<Value> {
    let origin = login["origin"].as_str().unwrap_or("");
    if args["origin"] != origin || rules::site_origin(origin).as_deref() != Some(origin) {
        return Ok(
            json!({"status":"error","error_kind":"browser_invalid_request",
            "output":"The saved sign-in does not match the site asked for"}),
        );
    }
    if store
        .get(&site_key(origin, reach))
        .await?
        .is_some_and(|saved| !reach.admits(saved["owner"].as_str()))
    {
        return Ok(
            json!({"status":"error","error_kind":"browser_invalid_request",
            "output":"This agent can't save a sign-in for this site"}),
        );
    }
    let record = json!({"origin":origin,"cookies":login["cookies"],"steps":login["steps"],
        "login_url":login["login_url"],"vault":rules::step_vaults(&login["steps"]),
        "saved_at":now(),"last_used":now(),"status":"signed_in","owner":owner,
        "id":site_id(origin, reach)});
    if serde_json::to_vec(&record)?.len() > rules::SITE_MAX_BYTES {
        return Ok(
            json!({"status":"error","error_kind":"browser_invalid_request",
            "output":"This site's sign-in is too large to save"}),
        );
    }
    sign_ins::keep(store, &site_key(origin, reach), record).await?;
    Ok(Value::Null)
}

/// Save one browser screenshot as an attachment of this run's reply.
async fn attach_screenshot(
    app: &App,
    call: tools::native::Call<'_>,
    authority: &Value,
    id: &str,
    label: Option<&str>,
    cancel: CancellationToken,
) -> Result<Value> {
    let image = tools::execute_trusted(
        "administrator_artifact_get",
        &json!({"artifact_id": id}),
        call.sid,
        &app.tool_socket,
        Some(authority.clone()),
        cancel,
    )
    .await?;
    let data = image["png_base64"]
        .as_str()
        .ok_or_else(|| anyhow!("Screenshot bytes unavailable"))?;
    let name = label.map_or_else(
        || format!("screenshot-{}.png", id.get(..8).unwrap_or(id)),
        |label| format!("{label}.png"),
    );
    crate::api::uploads::publish_reply_file(
        app,
        call.sid,
        call.run_id,
        id,
        &name,
        "image/png",
        data,
    )
    .await
    .map_err(|error| anyhow!(error.1))
}

/// The page preview a chat's server browser shows: whose run opened it, at which address, and
/// this one look, so every look gets a fresh browser.
#[derive(Clone)]
struct Looking {
    user: String,
    origin: String,
    look: String,
    at: u64,
}

/// The previews open in this process's chats. A restart forgets them, and the agent opens its
/// preview again; the browsers themselves close after a few idle minutes.
static LOOKING: std::sync::LazyLock<std::sync::Mutex<HashMap<String, Looking>>> =
    std::sync::LazyLock::new(Default::default);
/// How long an unused entry is kept; no browser stays open that long without a call.
const LOOKING_SECS: u64 = 3600;

/// Notes the preview `look` shows in chat `sid`, or that the chat's browser left it.
fn set_looking(sid: &str, look: Option<Looking>) {
    let mut all = LOOKING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    all.retain(|_, kept| kept.at + LOOKING_SECS > now());
    match look {
        Some(look) => all.insert(sid.to_owned(), look),
        None => all.remove(sid),
    };
}

/// The preview a call other than `preview` stays on. Opening a site, closing the browser or an
/// app sign-in leaves it, and so does losing the right to it; `allowed_sites` asks about sites.
async fn still_looking(
    app: &App,
    sid: &str,
    user: &str,
    args: &Value,
    signed_in: bool,
) -> Option<Looking> {
    let kept = LOOKING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(sid)
        .cloned()?;
    let navigates = args["steps"]
        .as_array()
        .is_some_and(|steps| steps.iter().any(|step| step["action"] == "navigate"));
    if signed_in
        || navigates
        || matches!(args["action"].as_str(), Some("navigate" | "close"))
        || kept.user != user
        || !crate::ui_pages::page_preview_stands(app, user, &kept.origin).await
    {
        set_looking(sid, None);
        return None;
    }
    if args["action"] == "allowed_sites" {
        return None;
    }
    let mut all = LOOKING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let current = all.get_mut(sid)?;
    current.at = now();
    Some(current.clone())
}

/// The browser authority `trusted` narrowed to one page preview: no site opens, and no saved
/// key or sign-in goes along.
fn look_only(trusted: &mut Value, looking: &Looking) {
    trusted["sites"] = json!({"allow":[],"block":[]});
    trusted["preview"] = json!({"origin":looking.origin,"look":looking.look});
}

/// Run a Browser Control tool in the worker's private browser. Screenshots, and recorded
/// frames when recording stops, are attached to the reply so the user sees them after the
/// browser closes; a failed attachment keeps the result and says why.
async fn execute_server(
    app: &App,
    call: tools::native::Call<'_>,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    use tools::native::NativeHost;
    tools::native_host::Host(app)
        .authorize(call, name, args, &cancel)
        .await?;
    let refused =
        |why: String| json!({"status":"error","error_kind":"browser_tool_split","output":why});
    // An action or argument only the person's own browser has; empty ones are dropped.
    let cleaned = match rules::own::server_args(name, args) {
        Ok(cleaned) => cleaned,
        Err(why) => return Ok(refused(why)),
    };
    let args = &cleaned;
    // An action another browser tool now owns answers with that tool (saved scripts too).
    if let Some(why) = rules::split::moved(name, args) {
        return Ok(refused(why));
    }
    // A script step owned by another tool runs when that tool would run now without asking, or
    // when it asks and a person approved this script call; never when that tool is off.
    if args["action"] == "script" {
        let others = match rules::split::script_owners(name, args) {
            Ok(others) => others,
            Err(why) => return Ok(refused(why)),
        };
        for other in others {
            let (permission, approved) = step_permission(app, call, other).await?;
            if !rules::split::step_allowed(permission, approved) {
                let why = if permission == "off" {
                    format!("This script has {other} steps, and {other} is off here; leave those steps out")
                } else {
                    format!("This script has {other} steps, and {other} asks before it runs; ask the person to approve the script, or call {other} for those steps")
                };
                return Ok(refused(why));
            }
        }
    }
    let (worker, args) = match rules::split::worker_call(name, args) {
        Ok(call) => call,
        Err(why) => return Ok(refused(why)),
    };
    browse(app, call, worker, &args, cancel).await
}

/// `tool`'s permission now in this call's chat and run (`off`, `ask` or `auto`), and whether a
/// person approved this call itself: its approval card, or a current saved approval.
async fn step_permission(
    app: &App,
    call: tools::native::Call<'_>,
    tool: &str,
) -> Result<(&'static str, bool)> {
    let visibility = crate::ability_controls(app, call.sid).await?.1;
    permission_under(app, call, tool, &visibility).await
}

/// Whether the person of this call may use the server browser with this agent: for going on there
/// while the app is closed. The call itself is decided again there, like any other.
async fn server_allowed(
    app: &App,
    call: tools::native::Call<'_>,
    visibility: &Value,
) -> Result<bool> {
    let mut there = visibility.clone();
    there["settings"][rules::SERVER_ABILITY]["browser"] = json!("server");
    Ok(permission_under(app, call, "browser_read", &there).await?.0 != "off")
}

/// [`step_permission`] with the agent's abilities as in `visibility`.
async fn permission_under(
    app: &App,
    call: tools::native::Call<'_>,
    tool: &str,
    visibility: &Value,
) -> Result<(&'static str, bool)> {
    let state = crate::ability_controls(app, call.sid).await?.2;
    let mode = crate::session_mode(app, call.sid).await?;
    let agent = crate::session_agent_id(app, call.sid).await?;
    let access = crate::shared_chat::live_access(
        &app.store,
        crate::shared_chat::actor(app),
        call.sid,
        &agent,
    )
    .await?;
    let run = app
        .store
        .get(&key("run", call.run_id))
        .await?
        .unwrap_or(Value::Null);
    let approved = rules::split::call_approved(&run, call.pending_id);
    let decision = crate::live_tool_decision(
        app,
        &access,
        tool,
        visibility,
        &state,
        &run["loaded_abilities"],
    )
    .for_execution_mode(&mode);
    let permission = match decision.permission {
        _ if !access.admitted() => "off",
        access::Permission::Auto => "auto",
        access::Permission::Ask => "ask",
        _ => "off",
    };
    Ok((permission, approved))
}

/// Which task's live preview the signed-in browser shows after this call, or why not
/// (docs/live-preview.md). Only an administrator's own sign-in opens one, never a test account's.
#[cfg(all(unix, feature = "administrator"))]
async fn task_preview(
    app: &App,
    call: tools::native::Call<'_>,
    authority: &Value,
    args: &Value,
) -> Result<std::result::Result<Option<String>, String>> {
    let own = authority["signed_in_as"].is_null();
    let token = authority["cookie"].as_str().filter(|_| own);
    crate::api::live_preview::agent_view(app, call.sid, call.run_id, token, args).await
}
#[cfg(not(all(unix, feature = "administrator")))]
async fn task_preview(
    _app: &App,
    _call: tools::native::Call<'_>,
    _authority: &Value,
    args: &Value,
) -> Result<std::result::Result<Option<String>, String>> {
    Ok(match args["preview_task"].as_str() {
        Some(task) if !task.is_empty() => Err("This app has no live preview".into()),
        _ => Ok(None),
    })
}

/// What a result of chat `sid` says about the draft `task` the browser shows: its id, and the files
/// that show the release instead because the draft no longer fits it.
async fn previewed(app: &App, sid: &str, task: &str) -> Result<serde_json::Map<String, Value>> {
    let mut fields = serde_json::Map::from_iter([("previewing".to_owned(), json!(task))]);
    #[cfg(all(unix, feature = "administrator"))]
    if let Some(left_out) = crate::api::live_preview::left_out(app, sid).await? {
        fields.insert("preview_left_out".into(), left_out);
    }
    #[cfg(not(all(unix, feature = "administrator")))]
    let _ = (app, sid);
    Ok(fields)
}

/// Which chats of `holders` have no run at work. One whose runs can't be looked up counts as at
/// work, also a shared chat used by a guest: its runs are kept with the chat's owner.
async fn resting(app: &App, holders: &Value) -> Vec<String> {
    let mut resting = Vec::new();
    for holder in holders.as_array().into_iter().flatten() {
        let (Some(sid), Some(user)) = (holder["session_id"].as_str(), holder["user_id"].as_str())
        else {
            continue;
        };
        let Ok(store) = app.store.for_user(user).await else {
            continue;
        };
        let runs = store.engine_repository();
        if !matches!(runs.newest_run_id(sid).await, Ok(Some(_))) {
            continue;
        }
        // A run that waits for the person needs no browser meanwhile.
        let working = runs.session_runs_with_status(sid, &["queued", "running"]);
        if working.await.is_ok_and(|runs| runs.is_empty()) {
            resting.push(sid.to_owned());
        }
    }
    resting
}

/// [`execute_server`] after the run's authority is checked.
pub(crate) async fn browse(
    app: &App,
    call: tools::native::Call<'_>,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    use tools::native::NativeHost;
    let host = tools::native_host::Host(app);
    // Whether this session holds a test sign-in (Diagnostics `test_login`) when the call starts:
    // reported on the result so a test that runs as the wrong account shows why. Never the cookie.
    let test_sign_in = match app.store.get(&persona_key(call.sid)).await? {
        None => json!("none"),
        Some(persona) => match persona_ended(&persona, call.run_id, now()) {
            Some(reason) => json!(format!("ended: {reason}")),
            None => json!("active"),
        },
    };
    // `preview` opens a page preview of this conversation. The preview address is made here from
    // the run's own chat and person, never from an argument, and its link goes only to the
    // browser: no result, error or stored call holds it.
    let preview = (name == "browser_read" && args["action"] == "preview").then(|| {
        (
            args["variant"].as_str().unwrap_or_default(),
            args["preview_session"]
                .as_str()
                .filter(|session| !session.is_empty()),
        )
    });
    let look = || async {
        let (variant, session) = preview.unwrap_or_default();
        crate::ui_pages::page_preview_look(app, host.actor(), call.sid, variant, session).await
    };
    let no_preview =
        |(kind, why): (&str, &str)| json!({"status":"error","error_kind":kind,"output":why});
    let mut looking = None;
    let mut leaving = None;
    if preview.is_some() {
        match look().await? {
            Err(why) => return Ok(no_preview(why)),
            Ok(open) => {
                // Like any navigation away from the app, a preview ends the browser's sign-in.
                leaving = Some(
                    json!({"action":"navigate","url":format!("{}/", open.origin),"signed_in":false}),
                );
                looking = Some(Looking {
                    user: host.actor().to_owned(),
                    origin: open.origin,
                    look: Uuid::new_v4().to_string(),
                    at: now(),
                });
            }
        }
    }
    let going = leaving.as_ref().unwrap_or(args);
    // A lapsed test sign-in is refused with its reason as the call's result, so the agent
    // sees why (an error here would surface only as a generic tool failure).
    let authority = match server_authority(&host, app, call.sid, call.run_id, going).await {
        Ok(authority) => authority,
        Err(error) if test_sign_in != "none" => {
            return Ok(json!({"status":"error","error_kind":"test_sign_in_ended",
                "output":format!("{error:#}"),"test_sign_in":test_sign_in}));
        }
        Err(error) => return Err(error),
    };
    let previewing = if name == "browser_read" {
        let shown = task_preview(app, call, &authority, args).await;
        // The draft sign-in reads administrator pages for the draft's sake: without the draft
        // it ends at once.
        if authority["draft"].is_string() && !matches!(shown, Ok(Ok(Some(_)))) {
            end_sign_in(app, call.sid).await?;
        }
        match shown? {
            Ok(None) if authority["draft"].is_string() => {
                return Ok(no_preview((
                    "preview_unavailable",
                    "This draft check has ended; navigate with preview_task again",
                )))
            }
            Ok(task) => task,
            Err(why) => return Ok(no_preview(("preview_unavailable", why.as_str()))),
        }
    } else {
        None
    };
    // The worker opens the page as always: the app decides by the browser's sign-in what it shows.
    let mut without_preview = args.clone();
    if let Some(fields) = without_preview.as_object_mut() {
        fields.remove("preview_task");
    }
    let args = &without_preview;
    // Signed out, the caller's own vault values and saved sign-in go to the worker for this
    // call only; the model never sees them. On another owner's agent only those saved
    // through that owner's agents (PERSONAL-REACH).
    let store = app.store.for_user(host.actor()).await?;
    let (reach, owner) = tools::native::personal_reach(&host, call.sid).await?;
    let mut trusted = authority.clone();
    let mut site = None;
    let signed_in = !authority["cookie"].is_null();
    if looking.is_some() {
        set_looking(call.sid, looking.clone());
    } else {
        looking = still_looking(app, call.sid, host.actor(), args, signed_in).await;
    }
    if let Some(looking) = &looking {
        look_only(&mut trusted, looking);
    } else if !signed_in {
        let vaults = rules::split::vault_names(args);
        if name == "browser_input" && !vaults.is_empty() {
            trusted["secrets"] = vault_values(&store, &vaults, None, &reach).await?;
        } else if name == "browser_read" && args["action"] == "navigate" {
            let origin = args["url"].as_str().and_then(rules::site_origin);
            if let Some(origin) = origin {
                if let Some(record) = store
                    .get(&site_key(&origin, &reach))
                    .await?
                    .filter(|record| reach.admits(record["owner"].as_str()))
                {
                    let names = rules::step_vaults(&record["steps"]);
                    trusted["secrets"] =
                        vault_values(&store, &names, Some(&origin), &reach).await?;
                    trusted["site"] = json!({"origin":origin,"cookies":record["cookies"],
                        "steps":record["steps"],"login_url":record["login_url"]});
                    site = Some((origin, record));
                }
            }
        }
    }
    // A full browser pool queues the call; it waits here rather than costing model steps.
    let max_wait = rules::limits::Limits::live().max_wait_seconds;
    // The person may choose another browser for the chat while the call waits in line.
    let decided = chat_browser(app, call.sid).await?;
    let waited = std::sync::atomic::AtomicBool::new(false);
    let mut output = rules::queue::wait(
        max_wait,
        || async {
            if waited.swap(true, std::sync::atomic::Ordering::Relaxed)
                && chat_browser(app, call.sid).await? != decided
            {
                let why = access::browser_choice::CHANGED_REFUSAL;
                return Ok(json!({"status":"denied","no_effect":true,"output":why}));
            }
            let mut trusted = trusted.clone();
            // A call may queue longer than a pass lasts, so each try brings its own.
            if preview.is_some() {
                match look().await? {
                    Ok(open) => trusted["preview"]["link"] = json!(open.link),
                    Err(why) => return Ok(no_preview(why)),
                }
            }
            let ask = |trusted: Value| {
                tools::execute_trusted(
                    name,
                    args,
                    call.sid,
                    &app.tool_socket,
                    Some(trusted),
                    cancel.clone(),
                )
            };
            let result = ask(trusted.clone()).await?;
            if result["error_kind"] != "browser_queued" {
                return Ok(result);
            }
            // Every browser is taken: the ones whose run is over give up their place sooner.
            let resting = resting(app, &result["holders"]).await;
            if resting.is_empty() {
                return Ok(result);
            }
            trusted["resting"] = json!(resting);
            ask(trusted).await
        },
        |seconds| {
            let cancel = cancel.clone();
            async move {
                tokio::select! {
                    () = cancel.cancelled() => false,
                    () = tokio::time::sleep(Duration::from_secs(seconds)) => true,
                }
            }
        },
    )
    .await?;
    if let Some(fields) = output.as_object_mut() {
        fields.insert("test_sign_in".into(), test_sign_in);
        if let Some(task) = previewing {
            fields.extend(previewed(app, call.sid, &task).await?);
        }
        // `user_id` names the browser's owner; a test-account browser's page is signed in as
        // the test account, so name it too.
        if let Some(account) = authority["signed_in_as"].as_str() {
            fields.insert("signed_in_as".into(), json!(account));
        }
    }
    let mut output = settle_sign_in(&store, args, output, site, &reach, &owner).await?;
    let entry = |shot: &Value| {
        shot["artifact_id"]
            .as_str()
            .map(|id| (id.to_owned(), shot["label"].as_str().map(str::to_owned)))
    };
    // A failed script still attaches the screenshot of its failing step.
    let ids: Vec<(String, Option<String>)> = if name == "browser_read"
        && args["action"] == "screenshot"
        && output["status"] == "success"
    {
        entry(&output).into_iter().collect()
    } else if (name == "browser_record"
        && args["action"] == "stop"
        && output["status"] == "success")
        || args["action"] == "script"
    {
        output["artifacts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(entry)
            .collect()
    } else {
        Vec::new()
    };
    for (index, (id, label)) in ids.iter().enumerate() {
        match attach_screenshot(app, call, &authority, id, label.as_deref(), cancel.clone()).await {
            Ok(file) if name == "browser_read" && args["action"] == "screenshot" => {
                output["attachment"] = file;
            }
            Ok(file) => output["artifacts"][index]["attachment"] = file,
            Err(error) => output["attachment_error"] = json!(error.to_string()),
        }
    }
    Ok(output)
}

/// The longest a remembered site approval lasts.
const SITE_GRANT_MAX_SECS: u64 = 24 * 3600;

/// Sites the user allowed for this conversation, or for all their conversations with the
/// session's agent, that have not expired.
async fn once_sites(store: &Store, sid: &str, agent: &str) -> Result<Vec<String>> {
    let at = now();
    let mut sites: Vec<String> =
        rules::grants::live(store.get(&rules::grants::chat_key(sid)).await?, at)
            .into_iter()
            .chain(rules::grants::live(
                store.get(&rules::grants::agent_key(agent)).await?,
                at,
            ))
            .map(|(host, _)| host)
            .collect();
    sites.sort_unstable();
    sites.dedup();
    Ok(sites)
}

/// Remember `site` for `seconds` (at most a day) in the record under `key`, dropping expired
/// grants and keeping the newest [`rules::ONCE_SITES_MAX`].
async fn grant_site(store: &Store, key: &str, site: &str, seconds: u64) -> Result<u64> {
    grant_site_by(store, key, site, seconds, None).await
}

/// [`grant_site`], by somebody other than the record's owner when `by` names them.
async fn grant_site_by(
    store: &Store,
    key: &str,
    site: &str,
    seconds: u64,
    by: Option<&str>,
) -> Result<u64> {
    let at = now();
    let expires = at + seconds.clamp(3600, SITE_GRANT_MAX_SECS);
    let mut grants: Vec<rules::grants::Grant> = rules::grants::given(store.get(key).await?, at)
        .into_iter()
        .filter(|grant| {
            (grant.host != site || grant.by.as_deref() != by) && grant.expires != u64::MAX
        })
        .collect();
    grants.push(rules::grants::Grant {
        host: site.to_owned(),
        expires,
        by: by.map(str::to_owned),
    });
    let skip = grants.len().saturating_sub(rules::ONCE_SITES_MAX);
    let grants: Vec<Value> = grants[skip..]
        .iter()
        .map(|grant| match &grant.by {
            Some(by) => json!({"host": grant.host, "expires_at": grant.expires, "by": by}),
            None => json!({"host": grant.host, "expires_at": grant.expires}),
        })
        .collect();
    store.put(key, &json!({"grants": grants})).await?;
    Ok(expires)
}

/// Ask the user to allow a site for Browser Control: an agent editor gets the Allow site panel
/// in this conversation, also in one of somebody else that they joined; anyone else is told the owner must add it. The agent never edits the
/// list itself.
async fn request_site(
    app: &App,
    call: tools::native::Call<'_>,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    use tools::native::NativeHost;
    let host = tools::native_host::Host(app);
    host.authorize(call, "request_site", args, &cancel).await?;
    let Some(site) = rules::server_sites(args["site"].as_str().unwrap_or(""))
        .into_iter()
        .next()
    else {
        anyhow::bail!("invalid_arguments: site is a host such as example.com");
    };
    let reason: String = args["reason"]
        .as_str()
        .unwrap_or("")
        .trim()
        .chars()
        .take(300)
        .collect();
    if reason.is_empty() {
        anyhow::bail!("missing_argument: reason says in one sentence why you need the site");
    }
    let (_, visibility, _) = host.ability_controls(call.sid).await?;
    let settings = &visibility["settings"][rules::SERVER_ABILITY];
    let list = |key: &str| rules::server_sites(settings[key].as_str().unwrap_or(""));
    let user = host.actor().to_owned();
    let store = app.store.for_user(&user).await?;
    let agent = host.session_agent_id(call.sid).await?;
    let mut allow = list("allow_sites");
    allow.extend(once_sites(&store, call.sid, &agent).await?);
    if visits_by_list(&app.store, &user, &agent, &visibility).await? {
        allow = page_sites(app, call.sid, &user, &agent, &visibility)
            .await?
            .allow;
    }
    let any = any_site(&app.store, &user, &agent, &visibility).await?;
    let allow = asked_against(allow, &site, any);
    let reply = |state: &str, message: String| {
        Ok(json!({"status":"success","output":{"site":site,"state":state,"message":message}}))
    };
    match rules::site_standing(&site, &allow, &list("block_sites")) {
        rules::SiteStanding::Allowed => {
            return reply(
                "allowed",
                format!("{site} is already allowed; open it with browser_read."),
            );
        }
        rules::SiteStanding::Blocked => {
            return reply("blocked", format!("{site} is on this agent's blocked sites; only the agent's owner can change that."));
        }
        rules::SiteStanding::Missing => {}
    }
    if !may_edit_sites(&store, &user, &agent).await? {
        return reply("owner_needed", format!("Only the agent's owner or an administrator can allow sites. Ask the user to have the owner add {site} under Browser Control, Allowed sites."));
    }
    // A site allowed in a chat or for the agent also opens for visitors there. Said also while none
    // is listed: the first one gives them the browser.
    let for_visitors =
        access::browser_choice::on_page(&visibility["settings"][rules::SERVER_ABILITY]);
    // In somebody else's chat (staff who joined a visitor's) the panel shows only to the person who
    // may answer it: `actor_id` keeps it from everybody else in the chat, its owner included.
    let request_id = digest(&json!([call.sid, call.run_id, call.pending_id]));
    let _guard = host.gate().lock().await;
    let panel = json!({
        "destination": rules::SITE_PANEL,
        "request_id": request_id,
        "actor_id": user,
        "agent_id": agent,
        "session_id": call.sid,
        "run_id": call.run_id,
        "host": site,
        "reason": reason,
        "visitors_too": for_visitors,
        "created_at": now(),
    });
    webagent_person_requests::open_panel(host.store(), call.sid, &panel).await?;
    reply("requested", format!("The Allow site panel for {site} is open in the user's conversation. End your turn now: you are told the user's answer and continue by yourself. Never ask twice."))
}

/// `save_site`: add a site to the agent's allowed sites for every user of the agent, exactly as
/// the owner's Abilities page does. Approval (by default) and who has the tool are the tool
/// policy's: the owner decides, so no editor check is made here.
async fn save_site_tool(
    app: &App,
    call: tools::native::Call<'_>,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    use tools::native::NativeHost;
    let host = tools::native_host::Host(app);
    host.authorize(call, "save_site", args, &cancel).await?;
    let Some(site) = rules::server_sites(args["site"].as_str().unwrap_or(""))
        .into_iter()
        .next()
    else {
        anyhow::bail!("invalid_arguments: site is a host such as example.com");
    };
    if args["reason"].as_str().unwrap_or("").trim().is_empty() {
        anyhow::bail!("missing_argument: reason says in one sentence why the agent needs the site");
    }
    let (_, visibility, _) = host.ability_controls(call.sid).await?;
    let settings = &visibility["settings"][rules::SERVER_ABILITY];
    let list = |key: &str| rules::server_sites(settings[key].as_str().unwrap_or(""));
    let reply = |state: &str, message: String| {
        Ok(json!({"status":"success","output":{"site":site,"state":state,"message":message}}))
    };
    let agent = host.session_agent_id(call.sid).await?;
    let actor = host.actor().to_owned();
    let any = any_site(&app.store, &actor, &agent, &visibility).await?;
    let allow = asked_against(list("allow_sites"), &site, any);
    match rules::site_standing(&site, &allow, &list("block_sites")) {
        rules::SiteStanding::Allowed => {
            return reply(
                "allowed",
                format!("{site} is already allowed for this agent; open it with browser_read."),
            );
        }
        rules::SiteStanding::Blocked => {
            return reply("blocked", format!("{site} is on this agent's blocked sites; only the agent's owner can change that."));
        }
        rules::SiteStanding::Missing => {}
    }
    crate::api::ability_admin::save_browser_site(app, &actor, &agent, &site)
        .await
        .map_err(|error| anyhow!("Could not save {site}: {}", error.1))?;
    reply("saved", format!("{site} is saved to this agent's allowed sites for every user; open it with browser_read."))
}

/// The Allow site panel's answer: `allow` adds the site to the agent's list, `remember` allows
/// it for the person answering, in this conversation (`scope` `chat`) or all their
/// conversations with the agent (`agent`), for `hours` (1 to 24), `dismiss` closes it. `once`
/// is `remember` for this conversation for a day. The panel closes on every device either way.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SiteDecision {
    session: String,
    request_id: String,
    decision: String,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    hours: Option<u64>,
}

/// The store with the panels of chat `sid`: `actor`'s own, or the chat owner's when `actor` is in
/// that chat now; `None` when they are not.
async fn panel_store(app: &App, actor: &str, sid: &str) -> Result<Option<Store>> {
    use webagent_chat_host_storage::shared_chat::SharedChatStore;
    let own = app.store.for_user(actor).await?;
    let Some((owner, agent, _)) = own.shared_standing(sid, actor).await? else {
        return Ok(Some(own));
    };
    if owner == actor {
        return Ok(Some(own));
    }
    let store = app.store.for_user(&owner).await?;
    let access = crate::shared_chat::live_access(&store, actor, sid, &agent).await?;
    Ok(access.admitted().then_some(store))
}

/// Answer the open Allow site panel; only the agent's editors may allow, as `request_site` checked.
pub(crate) async fn decide_site(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(body): Json<SiteDecision>,
) -> Result<Json<Value>, ApiError> {
    let actor = signed_in(&identity)?.to_owned();
    let valid_id =
        body.request_id.len() == 64 && body.request_id.bytes().all(|b| b.is_ascii_hexdigit());
    if Uuid::parse_str(&body.session).is_err() || !valid_id {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Invalid site request".into(),
        ));
    }
    let closed = || ApiError(StatusCode::CONFLICT, "Site request already closed".into());
    let own = app.store.for_user(&actor).await?;
    let store = panel_store(&app, &actor, &body.session)
        .await?
        .ok_or_else(closed)?;
    let key = format!("core_ui:{}", body.session);
    let saved = store.module_state(&key).await?;
    let state = &saved["state"];
    if state["destination"] != rules::SITE_PANEL
        || state["actor_id"] != actor.as_str()
        || state["request_id"] != body.request_id.as_str()
    {
        return Err(closed());
    }
    let site = state["host"].as_str().unwrap_or_default().to_owned();
    let agent = state["agent_id"].as_str().unwrap_or_default().to_owned();
    let result = match body.decision.as_str() {
        "allow" => {
            let added =
                crate::api::ability_admin::allow_browser_site(&app, &identity, &agent, &site)
                    .await?;
            json!({"allowed": true, "saved": added, "site": site})
        }
        "once" | "remember" => {
            if !may_edit_sites(&own, &actor, &agent).await? {
                return Err(ApiError(
                    StatusCode::FORBIDDEN,
                    "Only the agent's owner or an administrator can allow sites".into(),
                ));
            }
            let hours = if body.decision == "once" {
                24
            } else {
                body.hours.unwrap_or(0)
            };
            let scope = body.scope.as_deref().unwrap_or("chat");
            if !(1..=24).contains(&hours) || !matches!(scope, "chat" | "agent") {
                return Err(ApiError(
                    StatusCode::BAD_REQUEST,
                    "Remember a site for 1 to 24 hours, in this chat or all chats with this agent"
                        .into(),
                ));
            }
            let key = if scope == "agent" {
                rules::grants::agent_key(&agent)
            } else {
                rules::grants::chat_key(&body.session)
            };
            let expires = grant_site(&own, &key, &site, hours * 3600).await?;
            // For the visitor whose chat this is: in the chat's own record, under the name of the
            // person who allowed it (`webagent_browser_relay::visitor_sites`).
            if scope == "chat" && store.current_user_id() != actor {
                grant_site_by(&store, &key, &site, hours * 3600, Some(&actor)).await?;
            }
            json!({"allowed": true, "remembered": scope, "expires_at": expires, "site": site})
        }
        "dismiss" => json!({"dismissed": true}),
        _ => {
            return Err(ApiError(
                StatusCode::BAD_REQUEST,
                "decision is allow, remember or dismiss".into(),
            ))
        }
    };
    // The answer completes the request like a finished background call: the agent is told and
    // goes on by itself.
    let hours = if body.decision == "once" {
        24
    } else {
        body.hours.unwrap_or(24)
    };
    let outcome = match (body.decision.as_str(), result["remembered"].as_str()) {
        ("dismiss", _) => Outcome::Closed,
        ("allow", _) => Outcome::Answered(format!(
            "The person allowed {site} and saved it to this agent's allowed sites."
        )),
        (_, Some("agent")) => Outcome::Answered(format!(
            "The person allowed {site} in all their chats with this agent for {}.",
            plural_hours(hours)
        )),
        _ => Outcome::Answered(format!(
            "The person allowed {site} in this chat for {}.",
            plural_hours(hours)
        )),
    };
    let _guard = app.gate.lock().await;
    if !close_panel(&store, &body.session, &body.request_id, &outcome).await? {
        let Outcome::Answered(reply) = &outcome else {
            return Err(closed());
        };
        let mut tx = store.pool.begin().await.map_err(anyhow::Error::from)?;
        let ended = ended_as(&mut tx, &store, &body.session, &body.request_id).await?;
        // Closed elsewhere while this site was being allowed: the agent was told of that, so it
        // is told what holds now. After another Allow it already knows.
        if ended.as_deref() != Some("answered") {
            let notice = Notice {
                event: &format!("request:{}:allowed", body.request_id),
                run_id: state["run_id"].as_str(),
                title: &format!("Request: website {site}"),
                status: "answered",
                reply,
            };
            stage_notice(&mut tx, &store, &body.session, notice).await?;
        }
        tx.commit().await.map_err(anyhow::Error::from)?;
    }
    crate::wake::notify(&app).await;
    Ok(Json(result))
}

/// Run a browser tool: Browser Control's in the worker, the extension's for the chatting user.
pub(crate) async fn execute(
    app: &App,
    call: tools::native::Call<'_>,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    use tools::native::NativeHost;
    if name == "request_site" {
        return request_site(app, call, args, cancel).await;
    }
    if name == "save_site" {
        return save_site_tool(app, call, args, cancel).await;
    }
    if name == "browser_status" {
        return browser_status(app, call, args, cancel).await;
    }
    if rules::SERVER_TOOLS.contains(&name) {
        // The browser this call was decided for (`pending.browser`), never worked out again:
        // it runs there only while the chat still uses that browser, and never while unknown.
        let refused = |why: &str| json!({"status":"denied","no_effect":true,"output":why});
        return match decided_browser(app, call).await? {
            Err(why) => Ok(refused(why)),
            // The run's authority covers the call as the model made it, before it becomes the
            // extension's or the page's action.
            Ok(access::browser_choice::Browser::Own) => {
                tools::native_host::Host(app)
                    .authorize(call, name, args, &cancel)
                    .await?;
                let own = access::browser_choice::Browser::Own;
                let draft = match own_draft(app, call, args, own).await? {
                    Ok(draft) => draft,
                    Err(why) => return Ok(refused(&why)),
                };
                match rules::own::extension_call(name, &without_preview(args), draft.is_some()) {
                    Ok(mut action) => {
                        if draft.is_some() {
                            action = beside_chat(action, call.sid);
                        }
                        Box::pin(extension_action(
                            app,
                            call,
                            &action,
                            draft.as_deref(),
                            cancel,
                        ))
                        .await
                    }
                    Err(why) => Ok(refused(&why)),
                }
            }
            Ok(access::browser_choice::Browser::Page) => {
                tools::native_host::Host(app)
                    .authorize(call, name, args, &cancel)
                    .await?;
                let action = match rules::page::action(name, &without_preview(args)) {
                    Ok(action) => action,
                    Err(why) => return Ok(refused(&why)),
                };
                let page = access::browser_choice::Browser::Page;
                match own_draft(app, call, args, page).await? {
                    Ok(draft) => {
                        let action = if draft.is_some() {
                            beside_chat(action, call.sid)
                        } else {
                            action
                        };
                        Box::pin(page_action(app, call, &action, draft.as_deref(), cancel)).await
                    }
                    Err(why) => Ok(refused(&why)),
                }
            }
            Ok(access::browser_choice::Browser::Server) => {
                execute_server(app, call, name, args, cancel).await
            }
            Ok(access::browser_choice::Browser::Unknown) => {
                Ok(refused(access::browser_choice::UNKNOWN_REFUSAL))
            }
        };
    }
    Ok(json!({"status":"failed","no_effect":true,"output":format!("{name} is not a browser tool")}))
}

/// `browser_status`: which browser this chat's Browser Control calls drive and whether the
/// person's own browser is ready (`status`), or the agent's choice under `both` (`use`), which
/// the person's own choice outranks (`browser_choice::person_chose`).
async fn browser_status(
    app: &App,
    call: tools::native::Call<'_>,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    use access::browser_choice as choice;
    use tools::native::NativeHost;
    let host = tools::native_host::Host(app);
    host.authorize(call, "browser_status", args, &cancel)
        .await?;
    let visibility = crate::session_agent_abilities(app, call.sid).await?;
    let setting = visibility["settings"][choice::ABILITY]["browser"]
        .as_str()
        .unwrap_or("server")
        .to_owned();
    let key = format!("{}{}", choice::CHAT_RECORD, call.sid);
    if args["action"] == "use" {
        let _guard = app.gate.lock().await;
        let record = app.store.get(&key).await?;
        return match choice::agent_choice(
            &setting,
            record.as_ref(),
            args["browser"].as_str(),
            args["reason"].as_str().unwrap_or(""),
            now(),
        ) {
            Err(why) => Ok(json!({"status":"denied","no_effect":true,"output":why})),
            Ok(record) => {
                app.store.put(&key, &record).await?;
                Ok(
                    json!({"status":"success","output":{"browser":record["browser"],
                    "chosen_by":"agent","reason":record["reason"]}}),
                )
            }
        };
    }
    if choice::effective(&visibility) == choice::Browser::Page {
        let (user, agent) = (
            host.actor().to_owned(),
            host.session_agent_id(call.sid).await?,
        );
        let sites = page_sites(app, call.sid, &user, &agent, &visibility).await?;
        let seen = app.store.get(&rules::page::seen(&user, &agent)).await?;
        let open = seen.is_some_and(|seen| rules::page::is_open(&seen, now()));
        let mut output = json!({"setting":setting,"browser":"page","app_page_open":open,
            "sites":sites.view(&blocked_hosts(), true)});
        if !open {
            output["next_step"] = json!("The browser runs in the app on the person's device, and it is not seen open there yet. In the first seconds of a run that also happens with the app open: make your browser_read call anyway, it waits for the app. Only when that call says the app is closed, finish what needs no browser and end your turn.");
        }
        return Ok(json!({"status":"success","output":output}));
    }
    let record = app.store.get(&key).await?.unwrap_or(Value::Null);
    let record = if choice::tells(&visibility, &record) {
        record
    } else {
        Value::Null
    };
    let devices = device_list(&app.store, host.actor()).await?;
    let online: Vec<&Value> = devices.iter().filter(|d| d["online"] == true).collect();
    let (own_browser, mut next_step) = if devices.is_empty() {
        ("not_linked", format!("Give the person {}: it explains installing the {} browser extension in Chrome or Firefox.", install_url(), webagent_configuration::brand::name()))
    } else if online.is_empty() {
        (
            "offline",
            format!(
                "Ask the person to open the browser where they installed the {} extension.",
                webagent_configuration::brand::name()
            ),
        )
    } else if !online
        .iter()
        .any(|d| rules::extension_supported(d["version"].as_str(), rules::own::SHARED_MIN))
    {
        ("outdated", format!("Ask the person to download the extension again from {} and reload it in the browser's extensions page.", install_url()))
    } else {
        ("ready", String::new())
    };
    let in_use = choice::effective(&visibility);
    // It may go on in the server browser, which only a call it waited for starts.
    if own_browser == "offline" && choice::home(&visibility) == Some(in_use) {
        next_step = "The person's own browser is not open. Make your browser_read call anyway: it waits for that browser, and its result says how you go on. Do not end your turn before that.".into();
    }
    let mut output = json!({"setting":setting,
        "browser":choice::label(in_use),
        "chosen_by":record["set_by"],"reason":record["reason"],"own_browser":own_browser});
    // The sites of the browser in use: the own browser's here, as `browser_read`
    // `allowed_sites` cannot ask the extension; the server browser's through that action.
    if in_use == choice::Browser::Own {
        let parents_open = online
            .iter()
            .any(|d| rules::extension_supported(d["version"].as_str(), rules::BLOCKED_SITES_MIN));
        let agent = host.session_agent_id(call.sid).await?;
        let any = any_site(&app.store, host.actor(), &agent, &visibility).await?;
        output["sites"] = agent_sites(&visibility, any).view(&blocked_hosts(), parents_open);
        let knows =
            |d: &&Value| rules::extension_supported(d["version"].as_str(), rules::ANY_SITE_MIN);
        if any && next_step.is_empty() && !online.iter().any(knows) {
            next_step = any_site_update();
        }
    } else if in_use == choice::Browser::Server {
        output["sites"] = json!("browser_read allowed_sites lists the server browser's sites");
        let gone = match choice::home(&visibility) {
            Some(choice::Browser::Own) => Some("The person's own browser is gone"),
            Some(_) => Some("The person closed the app"),
            None => None,
        };
        if let Some(gone) = gone {
            next_step = format!("{gone}, so this run goes on in the server browser until it ends or they bring it back.");
        }
    }
    if !next_step.is_empty() {
        output["next_step"] = json!(next_step);
    }
    Ok(json!({"status":"success","output":output}))
}

/// The browser `call` was decided for, when the chat still uses exactly that one, as recorded
/// on its pending call (`browser_choice::recorded`), else why it must not run. A call with no
/// pending record (a script step) runs only on the server browser, and only while the chat
/// uses it.
async fn decided_browser(
    app: &App,
    call: tools::native::Call<'_>,
) -> Result<std::result::Result<access::browser_choice::Browser, &'static str>> {
    use access::browser_choice as choice;
    let run = app
        .store
        .get(&key("run", call.run_id))
        .await?
        .unwrap_or(Value::Null);
    let recorded = match rules::own::pending(&run, call.pending_id) {
        Some(pending) => choice::recorded(pending),
        None => Some(choice::Browser::Server),
    };
    let visibility = crate::session_agent_abilities(app, call.sid).await?;
    let now = choice::effective(&visibility);
    if let Some(home) = choice::home(&visibility) {
        let record = &visibility[choice::VISIBILITY_KEY];
        // The server browser is only for the run that went there, never for another one of the chat.
        // Nor for the other calls of the step that moved, which were written for the browser it left.
        if now == choice::Browser::Server
            && (!choice::went(record, call.run_id) || choice::moved_in(record, &run["model_turn"]))
        {
            return Ok(Err(choice::CHANGED_REFUSAL));
        }
        if choice::came_back(record, call.run_id) {
            let key = format!("{}{}", choice::CHAT_RECORD, call.sid);
            // All calls of that step were written for the server's page, so each of them hears it.
            let step = &run["model_turn"];
            let heard = record.get("heard");
            if heard.is_some_and(|heard| heard != step) {
                app.store.delete(&key).await?;
            } else {
                if heard.is_none() {
                    let mut told = record.clone();
                    told["heard"] = step.clone();
                    app.store.put(&key, &told).await?;
                    // It waits for that browser again instead of leaving at once.
                    forget_missed(app, call.sid).await?;
                }
                return Ok(Err(choice::back_text(home)));
            }
        }
    }
    Ok(match recorded {
        None => Err(choice::UNKNOWN_REFUSAL),
        Some(_) if now == choice::Browser::Unknown => Err(choice::UNKNOWN_REFUSAL),
        Some(browser) if browser != now => Err(choice::CHANGED_REFUSAL),
        Some(browser) => Ok(browser),
    })
}

/// Forgets that a run of the chat `sid` waited in vain ([`rules::page::still_away`]).
async fn forget_missed(app: &App, sid: &str) -> Result<()> {
    app.store
        .update(&rules::page::chat(sid), |chat| {
            let mut chat = chat;
            if let Some(fields) = chat.as_mut().and_then(Value::as_object_mut) {
                fields.remove("missed");
            }
            (chat, ())
        })
        .await
}

/// The browser the chat uses now: the agent's setting and, under `both`, the chat's record.
async fn chat_browser(app: &App, sid: &str) -> Result<access::browser_choice::Browser> {
    Ok(access::browser_choice::effective(
        &crate::session_agent_abilities(app, sid).await?,
    ))
}

/// What to do when the person's extension is older than Unrestricted.
fn any_site_update() -> String {
    format!("This agent may open any website, but the person's browser extension is too old for that and opens only the sites listed by name. Ask them to download it again from {} and reload it in the browser's extensions page (chrome://extensions in Chrome; in Firefox, install it again).", install_url())
}

/// The person's browser extension runs `args`: a Browser Control call decided for the own
/// browser and already authorized as the model made it (`execute`), turned into its extension
/// action (`rules::own::extension_call`). While the agent checks its own `draft` ([`own_draft`])
/// the extension may open this app, in a tab of its own and to look only.
async fn extension_action(
    app: &App,
    call: tools::native::Call<'_>,
    args: &Value,
    draft: Option<&str>,
    cancel: CancellationToken,
) -> Result<Value> {
    use tools::native::NativeHost;
    let host = tools::native_host::Host(app);
    // The person in the chat, also in a shared conversation: only their browser is used.
    let user = host.actor().to_owned();
    let agent = host.session_agent_id(call.sid).await?;
    let visibility = host.ability_controls(call.sid).await?.1;
    let any = any_site(&app.store, &user, &agent, &visibility).await?;
    let own = agent_sites(&visibility, any);
    let sites = own.allow.clone();
    // The never-list stored on the queued call: the app's own hosts plus the agent's blocked
    // hosts, for extensions older than 0.14.0 (`offer` decides per browser); the extension
    // checks it at every action, so a page reached by a click on a blocked site is refused too.
    let blocked = own.never(&blocked_hosts());
    let devices = device_list(&app.store, &user).await?;
    // The shared tools need the extension whose action messages they rely on.
    let new_enough =
        |d: &&Value| rules::extension_supported(d["version"].as_str(), rules::own::SHARED_MIN);
    let online = devices
        .iter()
        .filter(new_enough)
        .any(|d| d["online"] == true && d["outdated"] != true);
    let outdated = !online && devices.iter().any(|d| d["online"] == true);
    // A linked browser that is closed or out of reach may come back while the call waits.
    let minutes = rules::page::away_minutes(&visibility["settings"][rules::SERVER_ABILITY]);
    let chat_key = rules::page::chat(call.sid);
    let linked = |d: &&Value| new_enough(d) && d["outdated"] != true;
    let away = !online && !outdated && devices.iter().any(|d| linked(&d));
    let ids = |devices: &[Value]| -> Vec<String> {
        devices
            .iter()
            .filter(linked)
            .filter_map(|d| d["id"].as_str().map(str::to_owned))
            .collect()
    };
    let before = ids(&devices);
    let there = |d: &Value| d["online"] == true || away;
    // A browser that reads `blocked_sites` lets a parent of a blocked host open; an older one that
    // takes the call still gets the merged never-list (`offer`).
    let parents_open = devices.iter().any(|d| {
        there(d) && rules::extension_supported(d["version"].as_str(), rules::BLOCKED_SITES_MIN)
    });
    if away && draft.is_none() {
        let chat = app.store.get(&chat_key).await?.unwrap_or(Value::Null);
        let last = devices
            .iter()
            .filter(linked)
            .map(|d| d["last_seen"].as_u64());
        let seen = json!({"seen":last.max().flatten()});
        if rules::page::still_away(&chat, &seen, call.run_id) {
            if let Ok(Some(went)) =
                leave_own(app, call, &user, &agent, minutes, &before, &before).await
            {
                return Ok(went);
            }
            return Ok(app_closed(&rules::own::away(None)));
        }
    } else if !online {
        // Never the server browser instead, whatever the setting: the person sets up or opens their own.
        let (kind, output) = if outdated {
            ("extension_too_old", format!("The person's {} browser extension is too old for this; ask them to download it again from {} and reload it in the browser's extensions page (chrome://extensions in Chrome; in Firefox, install it again). Nothing was done.", webagent_configuration::brand::name(), install_url()))
        } else if devices.is_empty() {
            ("extension_not_linked", format!("The person has no {} browser extension linked. Give them {}: it explains installing it in Chrome or Firefox; it links to their account by itself while they are signed in. Nothing was done.", webagent_configuration::brand::name(), install_url()))
        } else {
            ("extension_not_open", format!("The person's browser with the {} extension is not open; ask them to open it (Chrome or Firefox). Nothing was done.", webagent_configuration::brand::name()))
        };
        return Ok(json!({"status":"failed","error_kind":kind,"no_effect":true,"output":output}));
    }
    // PERSONAL-REACH: on another owner's agent the person's devices and the tabs their other
    // agents opened stay theirs: the shared tab list and close are not offered, and page actions reach only tabs this chat opened
    // (the server pins each to its browser run; extension 0.7.2 keeps such calls, marked
    // `confined`, off the person's own agents' tabs and theirs off these).
    let whole = tools::native::personal_reach(&host, call.sid)
        .await?
        .0
        .all();
    // On another owner's agent a page action reaches only tabs this chat opened.
    let opened_key = format!("{OPENED}{}", call.sid);
    let confined;
    let mut pin = Value::Null;
    let args = if whole {
        args
    } else {
        // Only tabs of browser runs still linked with the same run id count.
        let live: Vec<(String, String)> = app
            .store
            .list(&format!("{DEVICES}{user}:"))
            .await?
            .iter()
            .filter(|d| {
                rules::extension_supported(d["version"].as_str(), rules::CONFINED_MIN)
                    && (away || rules::recently_seen(d["last_seen"].as_u64(), now()))
            })
            .filter_map(|d| Some((d["id"].as_str()?.to_owned(), d["boot"].as_str()?.to_owned())))
            .collect();
        if live.is_empty() && online {
            return Ok(json!({"status":"denied","no_effect":true,"output":format!(
                "The user's {} browser extension is too old for agents of other owners: ask them to update it to 0.7.2 or newer (download it again from {} and reload it in the browser's extensions page).",
                webagent_configuration::brand::name(),
                install_url()
            )}));
        }
        let opened: Vec<Value> = opened_tabs(app, &user, &opened_key)
            .await?
            .into_iter()
            .filter(|o| {
                live.iter().any(|(device, boot)| {
                    o["device"].as_str() == Some(device) && o["boot"].as_str() == Some(boot)
                })
            })
            .collect();
        match rules::confine_to_opened(args, &opened) {
            Ok((args, kept)) => {
                confined = args;
                pin = kept.unwrap_or(Value::Null);
                &confined
            }
            Err(why) => return Ok(json!({"status":"denied","no_effect":true,"output":why})),
        }
    };
    let to_app = draft.is_some() && rules::page::leads_to(&args["url"], &blocked_hosts());
    let checks_draft =
        |d: &Value| rules::extension_supported(d["version"].as_str(), rules::own::DRAFT_MIN);
    if draft.is_some()
        && !devices
            .iter()
            .any(|d| d["online"] == true && checks_draft(d))
    {
        return Ok(
            json!({"status":"failed","error_kind":"extension_too_old","no_effect":true,
            "output":format!("The person's {} browser extension is too old to check a draft; ask them to download it again from {} and reload it. Nothing was done.", webagent_configuration::brand::name(), install_url())}),
        );
    }
    if sites.is_empty() && draft.is_none() {
        return Ok(
            json!({"status":"denied","output":"No sites are allowed for this agent yet; the agent's owner adds them in the agent's browser settings"}),
        );
    }
    if let Some(url) = args["url"].as_str().filter(|_| !to_app) {
        if let Some(refusal) = own.refusal(url, parents_open) {
            return Ok(json!({"status":"denied","no_effect":true,"output":refusal}));
        }
    }
    // Blocked hosts (and their parents while no 0.14.0 browser is online) were refused just
    // above with their own reason; here only the app's own hosts, so a parent opens.
    let checked = if to_app || args["action"] == "screenshot" {
        Ok(())
    } else {
        rules::check_action(args, &sites, &blocked_hosts())
    };
    if let Err(error) = checked {
        return Ok(json!({"status":"denied","output":error.to_string()}));
    }
    // A page open to the agent only because it may open any site needs an extension that knows
    // that: an older one would refuse it as not listed.
    let only_any = args["url"]
        .as_str()
        .is_some_and(|url| !to_app && rules::only_any_site(url, &sites));
    let knows = |d: &Value| rules::extension_supported(d["version"].as_str(), rules::ANY_SITE_MIN);
    if only_any && !devices.iter().any(|d| there(d) && knows(d)) {
        return Ok(json!({"status":"denied","no_effect":true,
            "output":format!("{} Nothing was done.", any_site_update())}));
    }
    // Everyone but the agent's owner agrees to each listed site first (D3), operators the
    // owner appointed included; the extension checks the same agreed entries against the tab
    // at every action.
    let consent = if needs_consent(&app.store, &user, &agent).await? {
        let store = app.store.for_user(&user).await?;
        let agreed = agreed_sites(&store, &agent, &sites).await?;
        // The person's own app needs no agreement; for other tabs the extension checks it.
        let app_page = to_app || (draft.is_some() && args["url"].is_null());
        if let Err(entry) = rules::consent_refusal(args, &sites, &agreed).or_else(|entry| {
            if app_page {
                Ok(())
            } else {
                Err(entry)
            }
        }) {
            let place = format!(
                "Manage account → Linked browsers ({}/app?tab=account)",
                webagent_webapp::pages::public_origin()
            );
            let output = if entry.is_empty() {
                format!("The user has not agreed to any site for this agent in their own browser yet. Use open on a listed site first; then ask them to allow it under {place}.")
            } else {
                ask(&store, &agent, &entry).await?;
                format!("The user has not agreed to let this agent use {entry} in their own browser. This agent belongs to someone else, so they agree once per site: ask them to allow {entry} under {place}, then try again.")
            };
            return Ok(json!({"status":"denied","output":output}));
        }
        Some(agreed)
    } else {
        None
    };
    // One document per tool call: a retried call finds its earlier action instead of
    // queuing it again. The seed keeps the retired tool's name so a call retried across the
    // ability's removal still finds its action.
    let id = digest(&json!([
        "browser_extension_action",
        call.sid,
        call.pending_id
    ]));
    let key = format!("{CALLS}{user}:{id}");
    if app.store.get(&key).await?.is_none() {
        app.store
            .put(
                &key,
                &json!({"id":id,"session":call.sid,"args":args,"sites":sites,"blocked_sites":own.block,
                    "blocked_hosts":blocked,"app_hosts":blocked_hosts(),"consent":consent,"look":agent_look(app, &agent).await,
                    "pin":pin,"confined":!whole,"shared":true,"any_site":only_any,
                    "draft":draft.map(|_| draft_key(access::browser_choice::Browser::Own, &user, &agent)),
                    "state":"pending","created":now(),"until":now() + 60 * minutes}),
            )
            .await?;
    }
    let (mut result, doc) = outcome(
        app,
        call.sid,
        &key,
        access::browser_choice::Browser::Own,
        &cancel,
        rules::own::NOT_TAKEN,
    )
    .await?;
    if matches!(doc["state"].as_str(), Some("pending" | "offered")) {
        if result["status"] == "failed" && result["no_effect"] != true {
            // Nobody took it. A browser that is there all the same did not want it, or came back
            // without the tab it was for: that is no reason to wait for the person.
            let back = device_list(&app.store, &user).await?;
            if !back.iter().filter(linked).any(|d| d["online"] == true) {
                let missed = json!({"run":call.run_id,"until":doc["until"]});
                // The chat's record never decides how the call itself ended.
                let _ = note_page_chat(app, &chat_key, "missed", missed).await;
                if draft.is_none() {
                    let after = ids(&back);
                    let went = leave_own(app, call, &user, &agent, minutes, &before, &after).await;
                    if let Ok(Some(went)) = went {
                        return Ok(went);
                    }
                }
                return Ok(app_closed(&rules::own::away(Some(minutes))));
            }
        }
        result["no_effect"] = json!(true);
    } else if draft.is_none()
        && doc["device"].is_string()
        && access::browser_choice::own_may_move(&visibility)
    {
        // Addresses of the person's own browser are kept only where a move may need them.
        if result["status"] == "success" {
            let _ = note_address(app, &chat_key, &user, &result["output"]).await;
        }
        let last = rules::own::answered(call.run_id, &doc);
        let _ = note_page_chat(app, &chat_key, "own_last", last).await;
    }
    if result["status"] == "success" && draft.is_none() {
        let first = note_page_chat(app, &chat_key, "told", json!(now())).await;
        if first.unwrap_or(false) {
            let own = access::browser_choice::Browser::Own;
            let goes_on = moves(app, call, &user, &agent, own, &visibility).await;
            let goes_on = goes_on.unwrap_or(false);
            result["keep_open_note"] = json!(rules::own::keep_open(minutes, goes_on));
        }
    }
    if !whole && result["status"] == "success" {
        remember_replied(app, &user, &opened_key, args, &doc).await?;
    }
    if let (Some(task), Some(fields)) = (draft, result.as_object_mut()) {
        fields.extend(previewed(app, call.sid, &task).await?);
    }
    attach_taken_picture(app, call, &id, None, &mut result).await;
    Ok(result)
}

/// The picture in the `result` of an action done on the person's device (`extension_action`,
/// `page_action`), if one was taken, as an attachment of this run's reply instead: the model gets
/// it from there. `id` is the action's, `label` the agent's name for it. Its bytes say what it is.
async fn attach_taken_picture(
    app: &App,
    call: tools::native::Call<'_>,
    id: &str,
    label: Option<&str>,
    result: &mut Value,
) {
    let Some(mut output) = result["output"].as_object().cloned() else {
        return;
    };
    let Some(Value::String(image)) = output.remove("image") else {
        return;
    };
    let claimed = output.remove("mime");
    result["output"] = Value::Object(output);
    let taken = base64::engine::general_purpose::STANDARD
        .decode(&image)
        .ok()
        .and_then(|bytes| rules::picture::kind(&bytes))
        .filter(|(media, _)| claimed.is_none_or(|claimed| claimed == *media));
    let Some((media, ending)) = taken else {
        result["attachment_error"] =
            json!("The picture was not kept: it is not a PNG or JPEG of a usual size.");
        return;
    };
    // The same id for a retried call, which finds the saved file.
    let file = id.get(..32).unwrap_or(id);
    let name = label.map_or_else(
        || format!("screenshot-{}.{ending}", id.get(..8).unwrap_or(id)),
        |label| format!("{label}.{ending}"),
    );
    match crate::api::uploads::publish_reply_file(
        app,
        call.sid,
        call.run_id,
        file,
        &name,
        media,
        &image,
    )
    .await
    {
        Ok(saved) => result["attachment"] = saved,
        Err(error) => result["attachment_error"] = json!(error.1),
    }
}

/// `args` without the draft they ask for, which [`own_draft`] reads.
fn without_preview(args: &Value) -> Value {
    let mut args = args.clone();
    if let Some(fields) = args.as_object_mut() {
        fields.remove("preview_task");
    }
    args
}

/// `args` of a draft check's navigation with the chat's own conversation beside the page
/// ([`rules::page::beside_chat`]).
fn beside_chat(mut args: Value, sid: &str) -> Value {
    if rules::page::leads_to(&args["url"], &blocked_hosts()) {
        let url = args["url"].as_str().unwrap_or_default();
        args["url"] = json!(rules::page::beside_chat(url, sid));
    }
    args
}

/// Where the draft check of `user` with `agent` in `browser`, one of the person's two, is kept.
fn draft_key(browser: access::browser_choice::Browser, user: &str, agent: &str) -> String {
    if browser == access::browser_choice::Browser::Page {
        rules::page::draft(user, agent)
    } else {
        rules::own::draft(user, agent)
    }
}

/// The draft check in the person's `browser` (the one inside the app, or their own) after this
/// call, as its task's id, or why it cannot open: `preview_task` on a navigate to this app opens
/// one for the rest of the run, with a view-only sign-in. Only the relay uses that
/// (`webagent_browser_relay`, `draft`), or the extension for the tab it opens for the check.
async fn own_draft(
    app: &App,
    call: tools::native::Call<'_>,
    args: &Value,
    browser: access::browser_choice::Browser,
) -> Result<std::result::Result<Option<String>, String>> {
    use tools::native::NativeHost;
    let host = tools::native_host::Host(app);
    let asked = args["preview_task"].as_str();
    let user = host.actor().to_owned();
    let agent = host.session_agent_id(call.sid).await?;
    let key = draft_key(browser, &user, &agent);
    let kept = app.store.get(&key).await?;
    let mine = kept.as_ref().filter(|kept| {
        kept["session"] == call.sid
            && kept["run_id"] == call.run_id
            && kept["expires_at"].as_u64().unwrap_or(0) > now() + 5
    });
    let Some(task) = asked else {
        return Ok(Ok(
            mine.and_then(|mine| mine["task_id"].as_str().map(str::to_owned))
        ));
    };
    let end = |kept: Option<Value>| {
        let key = key.clone();
        async move {
            if let Some(token) = kept.as_ref().and_then(|kept| kept["cookie"].as_str()) {
                app.store.accounts_repository().logout(token).await?;
                app.store.delete(&key).await?;
            }
            anyhow::Ok(())
        }
    };
    if task.is_empty() {
        if let Some(mine) = mine {
            let _closed = task_preview(app, call, mine, args).await?;
            end(kept.clone()).await?;
        }
        return Ok(Ok(None));
    }
    let opens = browser == access::browser_choice::Browser::Own && args["action"] == "open";
    if args["action"] != "navigate" && !opens {
        return Ok(Err(rules::own::PREVIEW_ON_NAVIGATE.into()));
    }
    if !rules::page::leads_to(&args["url"], &blocked_hosts()) {
        return Ok(Err(format!(
            "preview_task opens this app: navigate to a page under {}",
            webagent_webapp::pages::public_origin()
        )));
    }
    let account = app
        .store
        .account_by_id(&user)
        .await?
        .ok_or_else(|| anyhow!("Caller unavailable"))?;
    if crate::access::require_administrator(&account).is_err()
        || !rules::pages::Pages::live().sign_in_app
        || !tools::native::personal_reach(&host, call.sid)
            .await?
            .0
            .all()
    {
        return Ok(Err("A draft opens only for an administrator, with an agent of their own or the app's, while agent browsers may sign in to this app".into()));
    }
    let token = match mine.and_then(|mine| mine["cookie"].as_str()) {
        Some(token) => token.to_owned(),
        None => {
            end(kept.clone()).await?;
            let signed = app
                .store
                .accounts_repository()
                .issue_draft_browser_session(
                    &user,
                    account["generation"].as_str().unwrap_or_default(),
                    now(),
                    rules::SIGN_IN_SECS,
                    webagent_accounts::AgentBrowserBinding {
                        agent_id: &agent,
                        allowed_session_ids: &[call.sid.to_owned()],
                    },
                    call.run_id,
                )
                .await?;
            let record = json!({"cookie":signed.token,"expires_at":signed.expires,
                "run_id":call.run_id,"session":call.sid,"task_id":task});
            app.store.put(&key, &record).await?;
            signed.token
        }
    };
    match task_preview(app, call, &json!({"cookie":token}), args).await {
        Ok(Ok(Some(shown))) => {
            if let Some(mut record) = app.store.get(&key).await? {
                record["task_id"] = json!(shown);
                app.store.put(&key, &record).await?;
            }
            Ok(Ok(Some(shown)))
        }
        other => {
            end(Some(json!({"cookie":token}))).await?;
            Ok(other?.and(Err("The draft could not be opened; try again".into())))
        }
    }
}

/// The browser inside the app, on the device of the person in the chat, runs `args`: a Browser
/// Control call decided for it and already authorized as the model made it (`execute`), turned
/// into its action (`rules::page::action`). An open page of that person's app takes it
/// (`webagent_browser_relay`); with none open nothing is done. While it checks its own `draft`
/// ([`own_draft`]) this app is one of its sites.
async fn page_action(
    app: &App,
    call: tools::native::Call<'_>,
    args: &Value,
    draft: Option<&str>,
    cancel: CancellationToken,
) -> Result<Value> {
    use tools::native::NativeHost;
    if args["action"] == "delay" {
        let ms = args["ms"].as_u64().unwrap_or(0);
        return Ok(tokio::select! {
            () = cancel.cancelled() => json!({"status":"failed","error_kind":"browser_cancelled","output":"Browser action cancelled"}),
            () = tokio::time::sleep(Duration::from_millis(ms)) => json!({"status":"success","output":{"waited_ms":ms}}),
        });
    }
    let host = tools::native_host::Host(app);
    let user = host.actor().to_owned();
    let agent = host.session_agent_id(call.sid).await?;
    let visibility = host.ability_controls(call.sid).await?.1;
    let mut sites = page_sites(app, call.sid, &user, &agent, &visibility).await?;
    let own = blocked_hosts();
    let here = own.first().filter(|_| draft.is_some());
    sites.allow.extend(here.cloned());
    let closed: &[String] = if here.is_some() { &[] } else { &own };
    if let Some(why) = rules::page::refusal(args, &sites, closed) {
        return Ok(json!({"status":"denied","no_effect":true,"output":why}));
    }
    // One document per tool call: a retried call finds its earlier action instead of queuing it
    // again. On an agent of somebody else the person agrees to each website, on their page.
    let id = digest(&json!(["browser_page_action", call.sid, call.pending_id]));
    let key = format!("{}{id}", rules::page::calls(&user, &agent));
    let minutes = rules::page::away_minutes(&visibility["settings"][rules::SERVER_ABILITY]);
    let chat_key = rules::page::chat(call.sid);
    if app.store.get(&key).await?.is_none() {
        let chat = app.store.get(&chat_key).await?.unwrap_or(Value::Null);
        let seen = app.store.get(&rules::page::seen(&user, &agent)).await?;
        if rules::page::still_away(&chat, &seen.unwrap_or(Value::Null), call.run_id) {
            if draft.is_none() {
                let page = access::browser_choice::Browser::Page;
                if let Ok(Some(went)) = go_on(app, call, &user, &agent, page, minutes).await {
                    return Ok(went);
                }
            }
            return Ok(app_closed(&rules::page::away(None)));
        }
        let ask_sites = needs_consent(&app.store, &user, &agent).await?;
        let look = agent_look(app, &agent).await;
        app.store
            .put(
                &key,
                &json!({"id":id,"session":call.sid,"args":args,"sites":sites.allow,"blocked":sites.block,
                    "ask_sites":ask_sites,"look":look,"view_only":here,"state":"pending","created":now(),"until":now() + 60 * minutes}),
            )
            .await?;
    }
    let (mut result, doc) = outcome(
        app,
        call.sid,
        &key,
        access::browser_choice::Browser::Page,
        &cancel,
        &rules::page::away(Some(minutes)),
    )
    .await?;
    if matches!(doc["state"].as_str(), Some("pending" | "offered")) {
        // Nobody took it, or the chat went to another browser meanwhile.
        if result["status"] == "failed" && result["no_effect"] != true {
            let missed = json!({"run":call.run_id,"until":doc["until"]});
            // The chat's record never decides how the call itself ended.
            let _ = note_page_chat(app, &chat_key, "missed", missed).await;
            if draft.is_none() {
                let page = access::browser_choice::Browser::Page;
                if let Ok(Some(went)) = go_on(app, call, &user, &agent, page, minutes).await {
                    return Ok(went);
                }
            }
            return Ok(app_closed(result["output"].as_str().unwrap_or("")));
        }
        result["no_effect"] = json!(true);
    }
    if result["status"] == "success" && draft.is_none() {
        let _ = note_address(app, &chat_key, &user, &result["output"]).await;
        let first = note_page_chat(app, &chat_key, "told", json!(now())).await;
        if first.unwrap_or(false) {
            let page = access::browser_choice::Browser::Page;
            let goes_on = moves(app, call, &user, &agent, page, &visibility).await;
            let goes_on = goes_on.unwrap_or(false);
            result["keep_open_note"] = json!(rules::page::keep_open(minutes, goes_on));
        }
    }
    if let (Some(task), Some(fields)) = (draft, result.as_object_mut()) {
        fields.extend(previewed(app, call.sid, &task).await?);
    }
    // No link to this app's own page there: it opens for the agent's draft check only.
    let in_app = rules::page::leads_to(&result["output"]["url"], &own);
    // Made here, not on the page: a window opened before the last release would not know it.
    if result["status"] == "success" && !in_app {
        let action = args["action"].as_str().unwrap_or("");
        let origin = doc["origin"]
            .as_str()
            .map_or_else(webagent_webapp::pages::public_origin, str::to_owned);
        rules::page::add_link(&mut result["output"], action, &origin, &agent, call.sid);
    }
    if args["action"] == "screenshot" {
        attach_taken_picture(app, call, &id, args["label"].as_str(), &mut result).await;
    }
    Ok(result)
}

/// Sets `field` in the chat's record `key` ([`rules::page::chat`]); true when it had none yet.
async fn note_page_chat(app: &App, key: &str, field: &str, value: Value) -> Result<bool> {
    let kept = app.store.get(key).await?;
    if field == "told" && kept.is_some_and(|chat| !chat["told"].is_null()) {
        return Ok(false);
    }
    app.store
        .update(key, |chat| {
            let mut chat = chat.filter(Value::is_object).unwrap_or_else(|| json!({}));
            let first = chat[field].is_null();
            chat[field] = value;
            (Some(chat), first)
        })
        .await
}

/// Keeps in the chat's record `key` the address of the tab a result is about, for going on elsewhere.
async fn note_address(app: &App, key: &str, user: &str, output: &Value) -> Result<()> {
    let mut chat = app.store.get(key).await?.unwrap_or_else(|| json!({}));
    if rules::page::note_address(&mut chat, user, output) {
        let tabs = chat["tabs"].take();
        note_page_chat(app, key, "tabs", tabs).await?;
    }
    Ok(())
}

/// [`go_on`] from the person's own browser, unless they took it back ([`rules::own::gone`]): the
/// linked browsers' ids as the wait began and now.
async fn leave_own(
    app: &App,
    call: tools::native::Call<'_>,
    user: &str,
    agent: &str,
    minutes: u64,
    before: &[String],
    after: &[String],
) -> Result<Option<Value>> {
    let chat = app.store.get(&rules::page::chat(call.sid)).await?;
    let last = chat.map_or(Value::Null, |mut chat| chat["own_last"].take());
    let before: Vec<&str> = before.iter().map(String::as_str).collect();
    let after: Vec<&str> = after.iter().map(String::as_str).collect();
    if !rules::own::gone(&last, call.run_id, &before, &after) {
        // The run's next call, which no longer sees what was unlinked, does not leave either.
        let taken = json!({"run":call.run_id,"taken":true});
        note_page_chat(app, &rules::page::chat(call.sid), "own_last", taken).await?;
        return Ok(None);
    }
    let own = access::browser_choice::Browser::Own;
    go_on(app, call, user, agent, own, minutes).await
}

/// Lets the call's run go on in the server browser now that `from`, the app's browser or the
/// person's own, stayed away, and says so in the call's result; `None` where it may not ([`moves`], by the settings as they are now).
async fn go_on(
    app: &App,
    call: tools::native::Call<'_>,
    user: &str,
    agent: &str,
    from: access::browser_choice::Browser,
    minutes: u64,
) -> Result<Option<Value>> {
    use access::browser_choice as choice;
    let visibility = crate::session_agent_abilities(app, call.sid).await?;
    if !moves(app, call, user, agent, from, &visibility).await? {
        return Ok(None);
    }
    let chat = app.store.get(&rules::page::chat(call.sid)).await?;
    let tabs = chat.map_or(Value::Null, |mut chat| chat["tabs"].take());
    let key = format!("{}{}", choice::CHAT_RECORD, call.sid);
    let run = app.store.get(&crate::key("run", call.run_id)).await?;
    let mut went = choice::away_record(call.run_id, now());
    went["step"] = run.map_or(Value::Null, |mut run| run["model_turn"].take());
    app.store.put(&key, &went).await?;
    let output = if from == choice::Browser::Own {
        rules::own::moved(minutes, &tabs, user)
    } else {
        rules::page::moved(minutes, &tabs, user)
    };
    Ok(Some(
        json!({"status":"failed","no_effect":true,"moved_to":"server","output":output,
        "source_kind":"untrusted_browser_observation"}),
    ))
}

/// Whether the call's run goes on in the server browser when `from` stays away: the agent's
/// setting says so, the person has an account and may use that browser with this agent.
async fn moves(
    app: &App,
    call: tools::native::Call<'_>,
    user: &str,
    agent: &str,
    from: access::browser_choice::Browser,
    visibility: &Value,
) -> Result<bool> {
    if access::browser_choice::home(visibility) != Some(from) {
        return Ok(false);
    }
    let caller = app.store.live_access(user, agent).await?;
    Ok(caller.principal.role != webagent_access::Role::Guest
        && server_allowed(app, call, visibility).await?)
}

/// The result of a call no open page of the person's app, or no browser of theirs, took. `app_closed` makes the run end as
/// one that waits for the person (engine `app_left`).
fn app_closed(why: &str) -> Value {
    json!({"status":"failed","no_effect":true,"app_closed":true,"output":why,
        "source_kind":"untrusted_browser_observation"})
}

/// Whether `user` browses inside the app as a visitor, who has the owner's lists and nothing else.
async fn visits_by_list(
    store: &Store,
    user: &str,
    agent: &str,
    visibility: &Value,
) -> Result<bool> {
    use access::browser_choice::{effective, Browser};
    if effective(visibility) != Browser::Page {
        return Ok(false);
    }
    let access = store.live_access(user, agent).await?;
    Ok(access.principal.role == webagent_access::Role::Guest)
}

/// The websites the agent may use in the browser inside the app for this chat.
async fn page_sites(
    app: &App,
    sid: &str,
    user: &str,
    agent: &str,
    visibility: &Value,
) -> Result<rules::OwnSites> {
    if visits_by_list(&app.store, user, agent, visibility).await? {
        let lists = webagent_browser_relay::visitor_sites(&app.store, user, agent, &[sid]).await?;
        // The call goes to the visitor's own device: the owner's other blocked sites stay unsaid.
        return Ok(rules::OwnSites {
            block: lists.blocked_within(),
            refused: Vec::new(),
            allow: lists.sites.allow,
        });
    }
    let store = app.store.for_user(user).await?;
    Ok(rules::page::sites(
        &visibility["settings"][rules::SERVER_ABILITY],
        &blocked_hosts(),
        once_sites(&store, sid, agent).await?,
        any_site(&app.store, user, agent, visibility).await?,
    ))
}

/// Waits for the outcome of the queued action `key`, decided for `browser`: the tool's result
/// and the action's last document. `unclaimed` is the answer when nothing took it in time.
async fn outcome(
    app: &App,
    sid: &str,
    key: &str,
    browser: access::browser_choice::Browser,
    cancel: &CancellationToken,
    unclaimed: &str,
) -> Result<(Value, Value)> {
    let mut ticks: u32 = 0;
    let mut pause = TICK;
    loop {
        tokio::select! {
            _ = cancel.cancelled() => {
                let untaken = withdraw(&app.store, key).await.unwrap_or(false);
                return Ok((json!({"status":"failed","error_kind":"browser_cancelled","no_effect":untaken,"output":"Browser action cancelled"}), Value::Null));
            }
            _ = tokio::time::sleep(pause) => {}
        }
        let Some(doc) = app.store.get(key).await? else {
            return Ok((
                json!({"status":"failed","error_kind":"browser_dropped","output":"Browser action was dropped before it ran"}),
                Value::Null,
            ));
        };
        // A switch to another browser stops an action nothing has picked up yet; one that was
        // taken reports its real result.
        ticks += 1;
        if ticks % RECHECK_TICKS == 0
            && matches!(doc["state"].as_str(), Some("pending" | "offered"))
            // A failed read or withdraw is tried again next tick, the action still queued.
            && matches!(chat_browser(app, sid).await, Ok(now) if now != browser)
            && withdraw_unclaimed(&app.store, key).await.unwrap_or(false)
        {
            return Ok((
                json!({"status":"denied","no_effect":true,
                "output":access::browser_choice::CHANGED_REFUSAL}),
                doc,
            ));
        }
        let at = now();
        let untaken = matches!(doc["state"].as_str(), Some("pending" | "offered"));
        // A call with an end (`until`) waits for the person: it says that somebody still waits, and
        // an app that is about to restart does not wait for it.
        if let Some(until) = doc["until"].as_u64().filter(|_| untaken) {
            let restarts = !app.ready.load(std::sync::atomic::Ordering::Acquire);
            if (restarts || at > until) && withdraw_unclaimed(&app.store, key).await? {
                let result = if restarts {
                    json!({"status":"failed","error_kind":"app_restarting","no_effect":true,
                        "output":"The app restarts, so the browser did not take this call yet. Nothing was done: call it again."})
                } else {
                    json!({"status":"failed","error_kind":"browser_not_open","output":unclaimed})
                };
                return Ok((result, doc));
            }
            if at >= doc["waiting"].as_u64().unwrap_or(0) + WAITING_SECS {
                // A busy database does not end the wait: the next look tries again.
                let _ = still_waiting(&app.store, key, at).await;
            }
        }
        // Nobody is there: look less often until somebody takes it.
        let long = at > doc["created"].as_u64().unwrap_or(at) + rules::OFFLINE_SECS;
        pause = if long && doc["state"] == "pending" {
            4 * TICK
        } else {
            TICK
        };
        let result = match doc["state"].as_str() {
            // Page text, titles and addresses come from outside: labelled like Browser
            // Control's results.
            Some("replied") => json!({"status":"success","output":doc["output"],
                "source_kind":"untrusted_browser_observation"}),
            Some("failed") => {
                let error = doc["error"].as_str().unwrap_or("no detail");
                let status = if doc["started"] == true {
                    "uncertain"
                } else {
                    "failed"
                };
                // The error text can quote the page, so it is labelled like a result.
                let mut failed = json!({"status":status,"output":format!("Browser: {error}"),
                    "source_kind":"untrusted_browser_observation"});
                // The page or the extension says in one fixed word why.
                if status == "failed" && doc["kind"].is_string() {
                    failed["error_kind"] = doc["kind"].clone();
                }
                failed
            }
            Some("pending" | "offered") if doc["until"].is_null() && rules::stale(&doc, at) => {
                // Taken at this very moment: its result counts.
                if !withdraw_unclaimed(&app.store, key).await? {
                    continue;
                }
                json!({"status":"failed","error_kind":"browser_not_open","output":unclaimed,
                        "source_kind":"untrusted_browser_observation"})
            }
            Some("claimed") if rules::stale(&doc, at) => {
                let why = match doc["args"]["action"].as_str() {
                    Some("open" | "navigate") => "The browser took the call but did not say in time how it ended: the page may be open, still loading or not opened. See what is open with browser_read tabs, then read it or open the address again.",
                    _ => "The browser took the action but sent no result; read the page before acting again",
                };
                json!({"status":"uncertain","output":why,
                        "source_kind":"untrusted_browser_observation"})
            }
            _ => continue,
        };
        return Ok((result, doc));
    }
}

/// In a confined chat, record the tabs a replied action `doc` for `args` gave it: the one its
/// `open` returned and the ones its clicks opened that the extension gave it (`adopted`), never
/// a tab the person kept (`rules::adopted_tabs`).
async fn remember_replied(
    app: &App,
    user: &str,
    opened_key: &str,
    args: &Value,
    doc: &Value,
) -> Result<()> {
    let mut tabs = rules::adopted_tabs(&doc["output"]);
    if args["action"] == "open" {
        tabs.extend(doc["output"]["tab"].as_i64());
    }
    if let (Some(device), Some(boot)) = (doc["device"].as_str(), doc["boot"].as_str()) {
        for tab in tabs {
            let entry = json!({"tab":tab,"device":device,"boot":boot});
            remember_opened(app, user, opened_key, entry).await?;
        }
    }
    Ok(())
}

/// Per chat on another owner's agent: the extension tabs its `open` calls returned.
const OPENED: &str = "browser_opened_tabs:";

/// The tabs this chat opened, newest last: `{tab, device, boot}`.
async fn opened_tabs(app: &App, user: &str, key: &str) -> Result<Vec<Value>> {
    let store = app.store.for_user(user).await?;
    Ok(store
        .get(key)
        .await?
        .and_then(|doc| doc["tabs"].as_array().cloned())
        .unwrap_or_default())
}

/// Add `entry` to the tabs this chat opened, keeping the newest 20. Under the app gate, so
/// two opens at once both stay recorded.
async fn remember_opened(app: &App, user: &str, key: &str, entry: Value) -> Result<()> {
    let _guard = app.gate.lock().await;
    let mut tabs = opened_tabs(app, user, key).await?;
    tabs.retain(|t| *t != entry);
    tabs.push(entry);
    let skip = tabs.len().saturating_sub(20);
    let store = app.store.for_user(user).await?;
    store.put(key, &json!({"tabs":&tabs[skip..]})).await?;
    Ok(())
}

/// Removes an action no browser has taken: true when it was still there and is gone, false when
/// somebody took it first. One step in the store, since the app's page and the run are served by
/// two processes.
async fn withdraw_unclaimed(store: &Store, key: &str) -> Result<bool> {
    store
        .update(key, |call| match call {
            Some(call) if matches!(call["state"].as_str(), Some("pending" | "offered")) => {
                (None, true)
            }
            other => (other, false),
        })
        .await
}

/// [`withdraw_unclaimed`]; a taken action stays for its result, marked so that the app's page does
/// not do it after the person took time to agree (`webagent_browser_relay`).
async fn withdraw(store: &Store, key: &str) -> Result<bool> {
    if withdraw_unclaimed(store, key).await? {
        return Ok(true);
    }
    store
        .update(key, |mut call| {
            if let Some(call) = call.as_mut().filter(|call| call["state"] == "claimed") {
                call["cancelled"] = json!(true);
            }
            (call, false)
        })
        .await
}

/// How often a tool that waits for the person says so in its call ([`rules::stale`]).
const WAITING_SECS: u64 = 10;

/// Notes at `at` in the action `key`, while nobody has taken it, that its tool still waits.
async fn still_waiting(store: &Store, key: &str, at: u64) -> Result<()> {
    store
        .update(key, |mut call| {
            let untaken =
                |call: &&mut Value| matches!(call["state"].as_str(), Some("pending" | "offered"));
            if let Some(call) = call.as_mut().filter(untaken) {
                call["waiting"] = json!(at);
            }
            (call, ())
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In a chat on another owner's agent, a replied action keeps the tabs the extension gave
    /// the chat (`adopted: true`) and its `open` result, never a tab the person kept.
    #[tokio::test]
    async fn a_confined_chat_keeps_only_the_tabs_it_was_given() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let key = format!("{OPENED}confined-chat");
        let click = json!({"action":"click","ref":"e1"});
        let reply = |new_tabs: Value| json!({"device":"dev-1","boot":"boot-1","output":{"new_tabs":new_tabs}});
        remember_replied(
            &app,
            "admin",
            &key,
            &click,
            &reply(json!([{"tab":7,"adopted":true},{"tab":8,"adopted":false}])),
        )
        .await
        .unwrap();
        let open = json!({"action":"open","url":"https://a.test"});
        let opened = json!({"device":"dev-1","boot":"boot-1","output":{"tab":9}});
        remember_replied(&app, "admin", &key, &open, &opened)
            .await
            .unwrap();
        let tabs: Vec<i64> = opened_tabs(&app, "admin", &key)
            .await
            .unwrap()
            .iter()
            .filter_map(|t| t["tab"].as_i64())
            .collect();
        assert_eq!(
            tabs,
            vec![7, 9],
            "adopted and opened tabs only, never the person's"
        );
        // Without the device's run id nothing is recorded.
        let key = format!("{OPENED}other-chat");
        remember_replied(
            &app,
            "admin",
            &key,
            &click,
            &json!({"output":{"new_tabs":[{"tab":3,"adopted":true}]}}),
        )
        .await
        .unwrap();
        assert!(opened_tabs(&app, "admin", &key).await.unwrap().is_empty());
    }

    /// A browser sign-in for the fixture administrator and the identity its requests carry.
    async fn sign_in(app: &App) -> (String, Value) {
        let key = format!("auth:{}", digest(&json!(Uuid::new_v4().to_string())));
        app.store
            .put_account_doc(
                &key,
                &json!({"generation":"fixture-generation","expires":now() + 3600}),
            )
            .await
            .unwrap();
        let identity =
            json!({"_user_id":"admin","generation":"fixture-generation","_auth_key":key});
        (key, identity)
    }

    async fn linked_device(app: &App, identity: &Value) -> HeaderMap {
        let code = link_code(
            State(app.clone()),
            Extension(identity.clone()),
            Json(json!({})),
        )
        .await
        .unwrap()
        .0;
        let linked = link(State(app.clone()), Json(json!({"code":code["code"]})))
            .await
            .unwrap()
            .0;
        let mut headers = HeaderMap::new();
        headers.insert(
            "authorization",
            format!("Bearer {}", linked["secret"].as_str().unwrap())
                .parse()
                .unwrap(),
        );
        headers.insert(VERSION_HEADER, "0.3.0".parse().unwrap());
        headers
    }

    /// One queued read for `admin`, so `next` answers at once instead of long-polling.
    async fn queue_read(app: &App, n: u64) {
        let id = format!("{n:064x}");
        app.store
            .put(
                &format!("{CALLS}admin:{id}"),
                &json!({"id":id,"session":"s","args":{"action":"read"},"sites":["example.com"],
                    "state":"pending","created":now()}),
            )
            .await
            .unwrap();
    }

    /// PERSONAL-REACH: on another owner's agent, saved keys that came through other owners'
    /// agents are not used, and site sign-ins live under that owner's own key: they never
    /// replace or reach the person's own, nor hers them, and her sign-ins page lists both.
    #[tokio::test]
    async fn saved_keys_and_sign_ins_stay_with_their_owners_agents() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let site = "https://example.com";
        for (name, owner) in [
            ("mine", json!("bob")),
            ("theirs", json!("carol")),
            ("older", Value::Null),
        ] {
            let entry = json!({"value":"v","origin":site,"owner":owner});
            app.store
                .put(&format!("core_vault:{name}"), &entry)
                .await
                .unwrap();
        }
        let names = ["mine", "theirs", "older"].map(str::to_owned);
        let bob = PersonalReach::Owner("bob".to_owned());
        let used = vault_values(&app.store, &names, None, &bob).await.unwrap();
        assert_eq!(
            used.as_object().unwrap().keys().collect::<Vec<_>>(),
            ["mine"]
        );
        let used = vault_values(&app.store, &names, None, &PersonalReach::All)
            .await
            .unwrap();
        assert_eq!(used.as_object().unwrap().len(), 3);
        let user = app.store.current_user_id().to_owned();
        let store = app.store.for_user(&user).await.unwrap();
        let mine = json!({"origin":site,"owner":user,"cookies":["mine"],"id":site_id(site, &PersonalReach::All)});
        store
            .put(&site_key(site, &PersonalReach::All), &mine)
            .await
            .unwrap();
        let login = json!({"origin":site,"cookies":["bobs"],"steps":[],"login_url":site});
        let args = json!({"origin":site});
        assert!(save_site(&store, &args, &login, &bob, "bob")
            .await
            .unwrap()
            .is_null());
        assert_ne!(site_key(site, &bob), site_key(site, &PersonalReach::All));
        assert_eq!(
            store
                .get(&site_key(site, &PersonalReach::All))
                .await
                .unwrap()
                .unwrap(),
            mine
        );
        let saved = store.get(&site_key(site, &bob)).await.unwrap().unwrap();
        assert_eq!(
            (saved["owner"].as_str(), &saved["cookies"]),
            (Some("bob"), &json!(["bobs"]))
        );
        let carol = PersonalReach::Owner("carol".to_owned());
        assert!(store.get(&site_key(site, &carol)).await.unwrap().is_none());
        // Her own agents' save replaces only her own sign-in.
        let again = json!({"origin":site,"cookies":["again"],"steps":[],"login_url":site});
        assert!(save_site(&store, &args, &again, &PersonalReach::All, &user)
            .await
            .unwrap()
            .is_null());
        let saved = store.get(&site_key(site, &bob)).await.unwrap().unwrap();
        assert_eq!(saved["cookies"], json!(["bobs"]));
        let Json(listed) = sites(State(app.clone()), Extension(json!({"_user_id":user})))
            .await
            .unwrap();
        let mut rows: Vec<(String, bool)> = listed["sites"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["id"].as_str().unwrap().to_owned(),
                    row["other_owner"] == true,
                )
            })
            .collect();
        rows.sort();
        // Both saves say where they were made, and each one told its person.
        for row in listed["sites"].as_array().unwrap() {
            assert_eq!(row["saved_in"], "the server browser, by an agent");
        }
        let told = webagent_notifications_host_storage::UserNotices::notices(&*store)
            .await
            .unwrap();
        assert_eq!(told["unread"], 2, "{told}");
        let newest = told["notices"][0]["message"].as_str().unwrap();
        assert!(newest.contains(site) && newest.contains("replaced"));
        let mut expected = vec![
            (site_id(site, &PersonalReach::All), false),
            (site_id(site, &bob), true),
        ];
        expected.sort();
        assert_eq!(rows, expected);
        let Json(removed) = forget_site(
            State(app.clone()),
            Extension(json!({"_user_id":user})),
            Path(site_id(site, &bob)),
        )
        .await
        .unwrap();
        assert_eq!(removed["removed"], true);
        assert!(store.get(&site_key(site, &bob)).await.unwrap().is_none());
        assert!(store
            .get(&site_key(site, &PersonalReach::All))
            .await
            .unwrap()
            .is_some());
    }

    /// Opening a site with a saved sign-in: the worker's text report ("restored",
    /// "signed_in_again") stays the result, renewed cookies never reach it, and they go back
    /// only into the record the call opened, under its owner's key (PERSONAL-REACH).
    #[tokio::test]
    async fn opening_a_saved_sign_in_reports_it_and_keeps_renewed_cookies_in_its_record() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let user = app.store.current_user_id().to_owned();
        let store = app.store.for_user(&user).await.unwrap();
        let site = "https://example.com";
        let bob = PersonalReach::Owner("bob".to_owned());
        let mine = json!({"origin":site,"owner":user,"cookies":["mine"],"status":"signed_in",
            "id":site_id(site, &PersonalReach::All)});
        store
            .put(&site_key(site, &PersonalReach::All), &mine)
            .await
            .unwrap();
        let bobs = json!({"origin":site,"owner":"bob","cookies":["old"],"status":"signed_in",
            "id":site_id(site, &bob)});
        store.put(&site_key(site, &bob), &bobs).await.unwrap();
        let args = json!({"action":"navigate","url":site});
        for (report, cookies) in [("restored", None), ("signed_in_again", Some("fresh"))] {
            let mut output = json!({"status":"success","site_login":report});
            if let Some(cookies) = cookies {
                output["site_cookies"] = json!([cookies]);
            }
            let result = settle_sign_in(
                &store,
                &args,
                output,
                Some((site.to_owned(), bobs.clone())),
                &bob,
                "bob",
            )
            .await
            .unwrap();
            assert_eq!(
                (result["status"].as_str(), result["site_login"].as_str()),
                (Some("success"), Some(report)),
                "{result}"
            );
            assert!(result.get("site_cookies").is_none(), "{result}");
            assert!(result.get("saved").is_none(), "{result}");
            let saved = store.get(&site_key(site, &bob)).await.unwrap().unwrap();
            assert_eq!(saved["status"], "signed_in");
            let expected = if cookies.is_some() {
                json!(["fresh"])
            } else {
                json!(["old"])
            };
            assert_eq!(saved["cookies"], expected, "{report}");
        }
        // The person's own sign-in for the site is untouched.
        assert_eq!(
            store
                .get(&site_key(site, &PersonalReach::All))
                .await
                .unwrap()
                .unwrap(),
            mine
        );
    }

    #[tokio::test]
    async fn outdated_extensions_are_seen_but_get_no_work() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let (_, identity) = sign_in(&app).await;
        let mut device = linked_device(&app, &identity).await;
        queue_read(&app, 1).await;
        // A 0.1.0 install sends no version; one below the minimum is refused the same way.
        for old in [None, Some("0.1.0")] {
            match old {
                None => device.remove(VERSION_HEADER),
                Some(v) => device.insert(VERSION_HEADER, v.parse().unwrap()),
            };
            let refused = next(State(app.clone()), device.clone())
                .await
                .err()
                .unwrap();
            assert_eq!(refused.0, StatusCode::UPGRADE_REQUIRED);
            assert!(refused.1.contains("install.html"), "{}", refused.1);
        }
        let listed = device_list(&app.store, "admin").await.unwrap();
        assert_eq!(listed[0]["online"], true);
        assert_eq!(listed[0]["outdated"], true);
        // The call stayed queued, and an up-to-date extension gets it.
        device.insert(VERSION_HEADER, "0.3.0".parse().unwrap());
        let offered = next(State(app.clone()), device).await.unwrap().0;
        assert_eq!(offered["call"]["args"]["action"], "read");
        assert_eq!(
            device_list(&app.store, "admin").await.unwrap()[0]["outdated"],
            false
        );
    }

    /// A call the own browser took and never answered stays for the tool that waits for it, which says
    /// that its effect is unknown; one for a tab of an earlier browser run ends at once.
    #[tokio::test]
    async fn calls_nobody_can_finish_end_truthfully_in_the_own_browser() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let (_, identity) = sign_in(&app).await;
        let mut device = linked_device(&app, &identity).await;
        device.insert("x-webagent-extension-boot", "second".parse().unwrap());
        let id = device_list(&app.store, "admin").await.unwrap()[0]["id"].clone();
        for (n, more) in [
            (
                2,
                json!({"state":"claimed","device":id,"claimed":now() - 125}),
            ),
            (
                3,
                json!({"state":"claimed","device":id,"claimed":now() - 190}),
            ),
            (4, json!({"pin":{"device":id,"boot":"first"}})),
            (5, json!({})),
            (6, json!({"state":"claimed","device":id,"claimed":now()})),
        ] {
            queue_read(&app, n).await;
            let key = format!("{CALLS}admin:{n:064x}");
            let mut call = app.store.get(&key).await.unwrap().unwrap();
            for (field, value) in more.as_object().unwrap() {
                call[field] = value.clone();
            }
            app.store.put(&key, &call).await.unwrap();
        }
        let offered = next(State(app.clone()), device.clone()).await.unwrap().0;
        assert_eq!(offered["call"]["id"], format!("{:064x}", 5));
        // A failure names its cause in one fixed word.
        let failed = json!({"id":format!("{:064x}", 6),"error":"Tab 2 is gone","started":false,
            "kind":"extension_no_tab"});
        let _ = result(State(app.clone()), device, Json(failed))
            .await
            .unwrap();
        let cancel = CancellationToken::new();
        let ended = |n: u64| {
            let (app, cancel) = (&app, &cancel);
            async move {
                let key = format!("{CALLS}admin:{n:064x}");
                let own = access::browser_choice::Browser::Own;
                outcome(app, "s", &key, own, cancel, "-").await.unwrap().0
            }
        };
        assert_eq!(ended(2).await["status"], "uncertain");
        assert_eq!(ended(3).await["error_kind"], "browser_dropped");
        let named = ended(6).await;
        assert_eq!(named["error_kind"], "extension_no_tab", "{named}");
        let gone = ended(4).await;
        assert_eq!(
            (&gone["status"], &gone["error_kind"]),
            (&json!("failed"), &json!("browser_not_open")),
            "{gone}"
        );
    }

    /// Only a chat whose run is over, or waits for the person, gives up its server browser sooner.
    #[tokio::test]
    async fn a_working_chat_keeps_its_browser_beside_the_own_browser() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let holders = json!([{"session_id":sid,"user_id":"admin"},
            {"session_id":sid,"user_id":"nobody"},{"session_id":"unknown","user_id":"admin"}]);
        assert!(resting(&app, &holders).await.is_empty(), "no run known");
        let run = crate::runtime_tests::queued(&app, &sid).await;
        assert!(resting(&app, &holders).await.is_empty());
        crate::runtime_tests::running(&app, &run, "works").await;
        assert!(resting(&app, &holders).await.is_empty());
        let key = format!("run:{run}");
        let mut over = app.run(&run).await.unwrap();
        over["status"] = json!("waiting_approval");
        over["pending"] = json!({"id":"p","name":"get_time","arguments":{},"state":"waiting"});
        app.store.put(&key, &over).await.unwrap();
        assert_eq!(resting(&app, &holders).await, [sid]);
    }

    /// The person's own browser, closed while the agent works: the call waits for it, then the run
    /// ends well; a browser that confirms a call twice has it once.
    #[tokio::test]
    async fn a_call_waits_for_the_persons_own_browser() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        crate::runtime_tests::enable_ability(&app, "browser_control").await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let store = app.store.for_agent("shared_default").await.unwrap();
        let mut settings = store.agent_abilities_for("shared_default").await.unwrap();
        let revision = settings["revision"].as_u64().unwrap();
        settings["settings"][rules::SERVER_ABILITY] = json!({"browser":"own","allow_sites":"shop.example",
                "block_sites":"admin.shop.example","app_wait_minutes":3});
        store
            .save_agent_abilities(&settings, revision)
            .await
            .unwrap();
        let act = |run_id: &'static str, pending_id: &'static str| {
            let (app, sid) = (app.clone(), sid.clone());
            async move {
                let call = tools::native::Call {
                    sid: &sid,
                    run_id,
                    generation: "",
                    pending_id,
                };
                // A parent of a blocked address waits like any other page.
                let args = if run_id == "one" {
                    json!({"action":"open","url":"https://shop.example/"})
                } else {
                    json!({"action":"read"})
                };
                extension_action(&app, call, &args, None, CancellationToken::new())
                    .await
                    .unwrap()
            }
        };
        let none = act("zero", "z").await;
        assert_eq!(none["error_kind"], "extension_not_linked");
        assert!(none["app_closed"].is_null(), "nothing to wait for");
        let (_, identity) = sign_in(&app).await;
        let mut device = linked_device(&app, &identity).await;
        device.insert(VERSION_HEADER, "0.19.0".parse().unwrap());
        // It asked for work once, which tells its version, and was closed long ago.
        queue_read(&app, 1).await;
        let _ = next(State(app.clone()), device.clone()).await.unwrap();
        let prefix = format!("{CALLS}admin:");
        for call in app.store.list(&prefix).await.unwrap() {
            let key = format!("{prefix}{}", call["id"].as_str().unwrap());
            app.store.delete(&key).await.unwrap();
        }
        let seen = |at: u64| {
            let app = app.clone();
            async move {
                let devices = format!("{DEVICES}admin:");
                let mut device = app.store.list(&devices).await.unwrap().remove(0);
                device["last_seen"] = json!(at);
                let key = format!("{devices}{}", device["id"].as_str().unwrap());
                app.store.put(&key, &device).await.unwrap();
            }
        };
        let closed_at = now() - 600;
        seen(closed_at).await;
        // Ends the wait of the one call in line.
        let over = || {
            let (app, prefix) = (app.clone(), prefix.clone());
            async move {
                loop {
                    let calls = app.store.list(&prefix).await.unwrap();
                    if let Some(mut call) = calls.into_iter().find(|c| c["state"] == "pending") {
                        let waits =
                            call["until"].as_u64().unwrap() - call["created"].as_u64().unwrap();
                        assert_eq!(waits, 180);
                        call["until"] = json!(now() - 1);
                        let key = format!("{prefix}{}", call["id"].as_str().unwrap());
                        app.store.put(&key, &call).await.unwrap();
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
        };
        let (closed, ()) = tokio::join!(act("one", "a"), over());
        assert!(
            closed["app_closed"] == true && closed["no_effect"] == true,
            "{closed}"
        );
        let text = closed["output"].as_str().unwrap();
        assert!(
            text.contains("for 3 minutes") && text.contains("Continue"),
            "{text}"
        );
        let again = tokio::time::timeout(Duration::from_secs(5), act("one", "b")).await;
        assert_eq!(again.unwrap()["app_closed"], true, "the same run");
        // A browser that is open but does not take the call is no reason to wait for the person.
        seen(now() + 30).await;
        let (refused, ()) = tokio::join!(act("two", "c"), over());
        assert_eq!(refused["error_kind"], "browser_not_open");
        assert!(
            refused["app_closed"].is_null() && refused["no_effect"] == true,
            "{refused}"
        );
        // Back in time, it takes the call. The answer to its confirmation is lost: asked again, it
        // still has the call, and nobody else does.
        seen(closed_at).await;
        let takes = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let offered = next(State(app.clone()), device.clone()).await.unwrap().0;
            let id = json!({"id":offered["call"]["id"]});
            for _ in 0..2 {
                let taken = ack(State(app.clone()), device.clone(), Json(id.clone())).await;
                assert!(taken.is_ok());
            }
            let other = linked_device(&app, &identity).await;
            assert!(ack(State(app.clone()), other, Json(id.clone()))
                .await
                .is_err());
            let done = json!({"id":id["id"],"output":{"tab":1,"text":"Hello"}});
            let _ = result(State(app.clone()), device.clone(), Json(done))
                .await
                .unwrap();
            assert!(ack(State(app.clone()), device.clone(), Json(id))
                .await
                .is_err());
        };
        let (back, ()) = tokio::join!(act("three", "d"), takes);
        assert_eq!(back["status"], "success", "{back}");
        let note = back["keep_open_note"].as_str().unwrap();
        assert!(
            note.contains("own browser") && note.contains("3 minutes"),
            "{note}"
        );
        assert!(note.contains("you stop there"), "{note}");
        let kept = app.store.get(&rules::page::chat(&sid)).await.unwrap();
        assert!(kept.unwrap()["tabs"].is_null(), "no address without a move");
    }

    /// "My browser, then server": the run, and only it, goes on in the server browser when the
    /// person's own browser stays away, hears the addresses, and can be brought back.
    #[tokio::test]
    async fn a_run_goes_on_when_the_persons_own_browser_is_gone() {
        use crate::runtime_tests::set_tool_permission;
        use access::browser_choice::{self as choice, Browser};
        let (_root, app) = crate::runtime_tests::fixture().await;
        crate::runtime_tests::enable_ability(&app, "browser_control").await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let store = app.store.for_agent("shared_default").await.unwrap();
        let mut settings = store.agent_abilities_for("shared_default").await.unwrap();
        let revision = settings["revision"].as_u64().unwrap();
        settings["settings"][rules::SERVER_ABILITY] =
            json!({"browser":choice::OWN_SERVER,"allow_sites":"shop.example"});
        store
            .save_agent_abilities(&settings, revision)
            .await
            .unwrap();
        let act = |run_id: &'static str, pending_id: &'static str, draft: Option<&'static str>| {
            let (app, sid) = (app.clone(), sid.clone());
            async move {
                let call = tools::native::Call {
                    sid: &sid,
                    run_id,
                    generation: "",
                    pending_id,
                };
                let read = json!({"action":"read"});
                extension_action(&app, call, &read, draft, CancellationToken::new())
                    .await
                    .unwrap()
            }
        };
        let run = crate::runtime_tests::queued(&app, &sid).await;
        let run: &'static str = Box::leak(run.into_boxed_str());
        // Without a linked browser the person sets one up: no move.
        let none = act(run, "a", None).await;
        assert_eq!(none["error_kind"], "extension_not_linked");
        assert!(none["moved_to"].is_null());
        let (_, identity) = sign_in(&app).await;
        let mut device = linked_device(&app, &identity).await;
        device.insert(VERSION_HEADER, "0.19.0".parse().unwrap());
        queue_read(&app, 1).await;
        let _ = next(State(app.clone()), device.clone()).await.unwrap();
        let prefix = format!("{CALLS}admin:");
        for call in app.store.list(&prefix).await.unwrap() {
            let key = format!("{prefix}{}", call["id"].as_str().unwrap());
            app.store.delete(&key).await.unwrap();
        }
        let seen = |at: u64| {
            let app = app.clone();
            async move {
                let devices = format!("{DEVICES}admin:");
                let mut device = app.store.list(&devices).await.unwrap().remove(0);
                device["last_seen"] = json!(at);
                let key = format!("{devices}{}", device["id"].as_str().unwrap());
                app.store.put(&key, &device).await.unwrap();
            }
        };
        let closed_at = now() - 600;
        // Ends the wait of the one call in line.
        let over = || {
            let (app, prefix) = (app.clone(), prefix.clone());
            async move {
                loop {
                    let calls = app.store.list(&prefix).await.unwrap();
                    if let Some(mut call) = calls.into_iter().find(|c| c["state"] == "pending") {
                        call["until"] = json!(now() - 1);
                        let key = format!("{prefix}{}", call["id"].as_str().unwrap());
                        app.store.put(&key, &call).await.unwrap();
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
        };
        // The browser works: the agent says what happens when it is closed, and the address is kept.
        let takes = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let offered = next(State(app.clone()), device.clone()).await.unwrap().0;
            let id = offered["call"]["id"].clone();
            let taken = ack(State(app.clone()), device.clone(), Json(json!({"id":id}))).await;
            assert!(taken.is_ok());
            let output = json!({"tab":1,"url":"https://shop.example/cart","text":"Hello"});
            let done = json!({"id":id,"output":output});
            let _ = result(State(app.clone()), device.clone(), Json(done))
                .await
                .unwrap();
        };
        let (works, ()) = tokio::join!(act(run, "b", None), takes);
        let note = works["keep_open_note"].as_str().unwrap();
        assert!(note.contains("you go on in the server's browser"), "{note}");
        // An open browser that does not take the call is not gone.
        seen(now() + 30).await;
        let (refused, ()) = tokio::join!(act(run, "c", None), over());
        assert_eq!(refused["error_kind"], "browser_not_open");
        assert!(refused["moved_to"].is_null());
        // Who may not use the server browser does not go there.
        seen(closed_at).await;
        set_tool_permission(&app, "browser_read", access::Permission::Off).await;
        let (stays, ()) = tokio::join!(act("other", "d", None), over());
        assert!(stays["app_closed"] == true && stays["moved_to"].is_null());
        set_tool_permission(&app, "browser_read", access::Permission::Auto).await;
        // A draft check never moves.
        let check = act(run, "e", Some("a-task")).await;
        assert!(check["moved_to"].is_null() && check["no_effect"] == true);
        assert_eq!(chat_browser(&app, &sid).await.unwrap(), Browser::Own);
        let (went, ()) = tokio::join!(act(run, "f", None), over());
        assert_eq!(went["moved_to"], "server", "{went}");
        assert!(went["no_effect"] == true && went["app_closed"].is_null());
        let text = went["output"].as_str().unwrap();
        assert!(
            text.contains("own browser") && text.contains("https://shop.example/cart"),
            "{text}"
        );
        assert_eq!(chat_browser(&app, &sid).await.unwrap(), Browser::Server);
        let decided = |run_id: &'static str| {
            let (app, sid) = (app.clone(), sid.clone());
            async move {
                let call = tools::native::Call {
                    sid: &sid,
                    run_id,
                    generation: "",
                    pending_id: "none",
                };
                decided_browser(&app, call).await.unwrap()
            }
        };
        assert_eq!(decided(run).await, Ok(Browser::Server));
        assert!(decided("other").await.is_err(), "only the run that went");
        // The other calls of the step that moved were written for the person's browser.
        let place = format!("{}{sid}", choice::CHAT_RECORD);
        let mut step = app.store.get(&key("run", run)).await.unwrap().unwrap();
        step["model_turn"] = json!(7);
        app.store.put(&key("run", run), &step).await.unwrap();
        let mut same = app.store.get(&place).await.unwrap().unwrap();
        same["step"] = json!(7);
        app.store.put(&place, &same).await.unwrap();
        assert_eq!(decided(run).await, Err(choice::CHANGED_REFUSAL));
        step["model_turn"] = json!(8);
        app.store.put(&key("run", run), &step).await.unwrap();
        assert_eq!(decided(run).await, Ok(Browser::Server));
        // Brought back, it hears so and waits for the person's browser again before it leaves.
        let back = choice::back_record(run, Browser::Own, 1);
        app.store.put(&place, &back).await.unwrap();
        assert_eq!(chat_browser(&app, &sid).await.unwrap(), Browser::Own);
        assert_eq!(decided(run).await, Err(choice::OWN_BACK));
        let (again, ()) = tokio::join!(act(run, "g", None), over());
        assert_eq!(again["moved_to"], "server", "after another wait");
        // Unlinked while the call waits, with an older browser still linked: the person took it back,
        // so nothing moves.
        let devices = format!("{DEVICES}admin:");
        let mut old = app.store.list(&devices).await.unwrap().remove(0);
        let used = format!("{devices}{}", old["id"].as_str().unwrap());
        old["id"] = json!("old-browser");
        app.store
            .put(&format!("{devices}old-browser"), &old)
            .await
            .unwrap();
        app.store.put(&place, &back).await.unwrap();
        assert_eq!(decided(run).await, Err(choice::OWN_BACK));
        let unlinked = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            app.store.delete(&used).await.unwrap();
            over().await;
        };
        let (left, ()) = tokio::join!(act(run, "h", None), unlinked);
        assert!(
            left["moved_to"].is_null() && left["no_effect"] == true,
            "{left}"
        );
        let next = act(run, "i", None).await;
        assert!(next["moved_to"].is_null(), "nor does the next call: {next}");
        app.store
            .put(&place, &choice::away_record(run, 1))
            .await
            .unwrap();
        // Gone with the run: the next one starts in the person's browser.
        let mut ended = app.store.get(&key("run", run)).await.unwrap().unwrap();
        ended["status"] = json!("completed");
        app.store.put(&key("run", run), &ended).await.unwrap();
        assert_eq!(chat_browser(&app, &sid).await.unwrap(), Browser::Own);
        // What the chat kept of its browsers is known to what deletes a chat.
        let kept = rules::page::chat(&sid);
        assert!(choice::chat_documents(&sid).contains(&kept));
        assert!(app.store.get(&kept).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn a_link_preview_names_the_account_and_leaves_the_code_usable() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let (_, identity) = sign_in(&app).await;
        let code = link_code(State(app.clone()), Extension(identity), Json(json!({})))
            .await
            .unwrap()
            .0["code"]
            .clone();
        let preview = link(
            State(app.clone()),
            Json(json!({"code":code,"preview":true})),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(preview["user_id"], "admin");
        assert!(preview["username"].is_string());
        assert!(preview.get("secret").is_none());
        // Looking did not use the code: it still links once, then never again.
        assert!(link(State(app.clone()), Json(json!({"code":code})))
            .await
            .is_ok());
        let used = link(
            State(app.clone()),
            Json(json!({"code":code,"preview":true})),
        )
        .await
        .err()
        .unwrap();
        assert_eq!(used.0, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn members_agree_to_each_site_and_only_they_can_change_it() {
        use axum::{body::Body, http::Request};
        use tower::ServiceExt;
        let (_root, app) = crate::runtime_tests::fixture().await;
        let account = app
            .store
            .create_user_account("ext_member", "fixture-only-password-hash")
            .await
            .unwrap();
        let member = account["user_id"].as_str().unwrap().to_owned();
        app.store
            .update_account_access(&member, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        app.store
            .set_agent_membership(
                &member,
                "shared_default",
                crate::access::Relationship::Member,
                0,
            )
            .await
            .unwrap();
        // The owner acting on their own agent needs no agreement; a member does.
        assert!(!needs_consent(&app.store, "admin", "shared_default")
            .await
            .unwrap());
        assert!(needs_consent(&app.store, &member, "shared_default")
            .await
            .unwrap());
        let sites = vec!["example.com".to_owned(), "crm.test".to_owned()];
        let store = app.store.for_user(&member).await.unwrap();
        ask(&store, "shared_default", "example.com").await.unwrap();
        assert!(agreed_sites(&store, "shared_default", &sites)
            .await
            .unwrap()
            .is_empty());
        let mut tokens = Vec::new();
        for (user, csrf) in [("admin", "a"), (member.as_str(), "m")] {
            let token = crate::runtime_tests::new_cookie();
            let generation =
                app.store.account_by_id(user).await.unwrap().unwrap()["generation"].clone();
            app.store
                .put_account_doc(
                    &format!("auth:{}", digest(&json!(token))),
                    &json!({"user_id":user,"generation":generation,"csrf":csrf,"expires":now()+3600}),
                )
                .await
                .unwrap();
            tokens.push((token, csrf));
        }
        let call = |who: usize, method: &str, path: String, csrf: bool| {
            let (token, token_csrf) = &tokens[who];
            let mut request = Request::builder()
                .method(method)
                .uri(path)
                .header("cookie", format!("v3_session={token}"));
            if csrf {
                request = request.header("x-csrf-token", *token_csrf);
            }
            let app = app.clone();
            let request = request.body(Body::empty()).unwrap();
            async move {
                let response = crate::api::router(app).oneshot(request).await.unwrap();
                let status = response.status();
                let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
                    .await
                    .unwrap();
                (
                    status,
                    serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null),
                )
            }
        };
        let (status, listed) = call(1, "GET", "/api/v3/browser/consents".into(), false).await;
        assert_eq!(status, StatusCode::OK);
        let row = &listed["consents"][0];
        assert_eq!(
            (row["host"].as_str(), row["state"].as_str()),
            (Some("example.com"), Some("asked"))
        );
        let id = row["id"].as_str().unwrap().to_owned();
        // Another account sees none of it and cannot allow it.
        let (_, theirs) = call(0, "GET", "/api/v3/browser/consents".into(), false).await;
        assert_eq!(theirs["consents"], json!([]));
        let path = format!("/api/v3/browser/consents/{id}");
        assert_eq!(
            call(0, "POST", path.clone(), true).await.0,
            StatusCode::NOT_FOUND
        );
        // Without the CSRF header the member's own change is refused; with it, it counts.
        assert_eq!(
            call(1, "POST", path.clone(), false).await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(call(1, "POST", path.clone(), true).await.0, StatusCode::OK);
        assert_eq!(
            agreed_sites(&store, "shared_default", &sites)
                .await
                .unwrap(),
            ["example.com"]
        );
        // Taking it back refuses the agent's next action there again.
        assert_eq!(
            call(1, "DELETE", path.clone(), true).await.0,
            StatusCode::OK
        );
        assert!(agreed_sites(&store, "shared_default", &sites)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(call(1, "DELETE", path, true).await.0, StatusCode::NOT_FOUND);
        // An operator the owner appoints may change the agent's site list, but still agrees
        // to each site before the agent acts in their own browser: the owner alone cannot
        // switch that question off for them.
        assert!(!may_edit_sites(&app.store, &member, "shared_default")
            .await
            .unwrap());
        let revision = app
            .store
            .agent_membership(&member, "shared_default")
            .await
            .unwrap()
            .unwrap()["revision"]
            .as_u64()
            .unwrap();
        app.store
            .assign_agent_membership(
                "admin",
                &member,
                "shared_default",
                crate::access::Relationship::Member,
                true,
                revision,
            )
            .await
            .unwrap();
        assert!(may_edit_sites(&app.store, &member, "shared_default")
            .await
            .unwrap());
        assert!(needs_consent(&app.store, &member, "shared_default")
            .await
            .unwrap());
        assert!(may_edit_sites(&app.store, "admin", "shared_default")
            .await
            .unwrap());
    }

    /// A call for the browser inside the app goes to that person's open page with that agent, is
    /// done by one page only, and comes back labelled as something a website said.
    #[tokio::test]
    async fn the_persons_open_page_does_the_agents_call() {
        use axum::{body::Body, http::Request};
        use tower::ServiceExt;
        let (_root, app) = crate::runtime_tests::fixture().await;
        crate::runtime_tests::enable_ability(&app, "browser_control").await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let token = crate::runtime_tests::new_cookie();
        let generation =
            app.store.account_by_id("admin").await.unwrap().unwrap()["generation"].clone();
        app.store
            .put_account_doc(
                &format!("auth:{}", digest(&json!(token))),
                &json!({"user_id":"admin","generation":generation,"csrf":"c","expires":now()+3600}),
            )
            .await
            .unwrap();
        let ask = |path: &'static str, body: Value| {
            let request = Request::post(format!("/api/v3/browser/page/work{path}"))
                .header("cookie", format!("v3_session={token}"))
                .header("x-csrf-token", "c")
                .header("x-browser-agent", "shared_default")
                .header("content-type", "application/json")
                .header("host", "127.0.0.1:4567")
                .header("origin", "http://127.0.0.1:4567")
                .body(Body::from(body.to_string()))
                .unwrap();
            let app = app.clone();
            async move {
                let response = crate::api::router(app).oneshot(request).await.unwrap();
                let status = response.status();
                let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
                    .await
                    .unwrap();
                let value = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
                (status, value)
            }
        };
        let page = json!({"page":"page-1","chats":[sid],"visible":true});
        // The agent works in another browser: the page need not wait.
        assert_eq!(ask("", page.clone()).await.1, json!({"off":true}));
        let store = app.store.for_agent("shared_default").await.unwrap();
        let mut settings = store.agent_abilities_for("shared_default").await.unwrap();
        let revision = settings["revision"].as_u64().unwrap();
        settings["settings"][rules::SERVER_ABILITY] =
            json!({"browser":"page","allow_sites":"shop.example"});
        store
            .save_agent_abilities(&settings, revision)
            .await
            .unwrap();

        // A page that asks for work leaves the record of a taken call a minute longer: the tool that
        // waits for it still reads how it ended.
        let calls = rules::page::calls("admin", "shared_default");
        let taken = now() - rules::ANSWER_SECS;
        let rows = [
            json!({"id":"a","state":"claimed","created":taken - 5,"claimed":taken - 5}),
            json!({"id":"b","state":"claimed","created":taken - 90,"claimed":taken - 90}),
            json!({"id":"z","session":sid,"args":{},"state":"pending","created":now()}),
        ];
        for row in &rows {
            let key = format!("{calls}{}", row["id"].as_str().unwrap());
            app.store.put(&key, row).await.unwrap();
        }
        assert_eq!(ask("", page.clone()).await.1["call"]["id"], "z");
        assert!(app.store.get(&format!("{calls}a")).await.unwrap().is_some());
        assert!(app.store.get(&format!("{calls}b")).await.unwrap().is_none());
        for id in ["a", "z"] {
            app.store.delete(&format!("{calls}{id}")).await.unwrap();
        }

        let act = |pending_id: &'static str, args: Value| {
            let (app, sid) = (app.clone(), sid.clone());
            async move {
                let call = tools::native::Call {
                    sid: &sid,
                    run_id: "run",
                    generation: "",
                    pending_id,
                };
                page_action(&app, call, &args, None, CancellationToken::new())
                    .await
                    .unwrap()
            }
        };
        // A draft check opens with a navigate to this app and nothing else.
        for (args, why) in [
            (json!({"action":"read","preview_task":"t"}), "navigate"),
            (
                json!({"action":"navigate","url":"https://other.example/","preview_task":"t"}),
                "opens this app",
            ),
        ] {
            let call = tools::native::Call {
                sid: &sid,
                run_id: "run",
                generation: "",
                pending_id: "p",
            };
            let refused = own_draft(&app, call, &args, access::browser_choice::Browser::Page)
                .await
                .unwrap()
                .unwrap_err();
            assert!(refused.contains(why), "{refused}");
        }
        // A wait is done at once, with no page of the app to take it.
        let waited = act("w", json!({"action":"delay","ms":20})).await;
        assert_eq!(waited["output"], json!({"waited_ms":20}), "{waited}");
        let elsewhere = json!({"action":"open","url":"https://other.example/"});
        assert_eq!(act("p0", elsewhere).await["status"], "denied");

        let open = json!({"action":"open","url":"https://shop.example/"});
        let person = async {
            let call = ask("", page.clone()).await.1["call"].clone();
            assert_eq!(call["args"]["url"], "https://shop.example/");
            assert_eq!(call["sites"], json!(["shop.example"]));
            assert_eq!(call["ask_sites"], false, "their own agent");
            assert!(call["look"]["name"].is_string(), "{call}");
            assert!(call["spoke"].is_null(), "nothing was written yet");
            let mine = json!({"page":"page-1","id":call["id"]});
            let other = json!({"page":"page-2","id":call["id"]});
            assert_eq!(
                ask("/result", mine.clone()).await.0,
                StatusCode::CONFLICT,
                "not taken yet"
            );
            assert_eq!(ask("/ack", other.clone()).await.0, StatusCode::CONFLICT);
            // The page has the call although the note beside it could not be written: an error would make it
            // drop a call that no other page may do any more (issue 985).
            sqlx::raw_sql(
                "CREATE TRIGGER busy BEFORE INSERT ON docs WHEN NEW.key LIKE 'browser_page_seen:%'
                 BEGIN SELECT RAISE(ABORT, 'database is locked'); END",
            )
            .execute(&app.store.pool)
            .await
            .unwrap();
            assert_eq!(ask("/ack", mine.clone()).await.0, StatusCode::OK);
            sqlx::raw_sql("DROP TRIGGER busy")
                .execute(&app.store.pool)
                .await
                .unwrap();
            // While it waits, the page hears of what the person writes meanwhile, and only of that.
            for (id, by, run) in [
                ("m1", "admin", Value::Null),
                ("m2", "admin", json!({"id":"automation"})),
                ("m3", "someone", Value::Null),
            ] {
                let run = json!({"id":id,"session_id":sid,"user_id":"admin","agent_id":"shared_default",
                    "status":"queued","text":"go on","module_binding":run});
                let mut tx = app.store.pool.begin().await.unwrap();
                app.store
                    .insert_chat(&mut tx, &sid, id, "user", &json!("go on"))
                    .await
                    .unwrap();
                tx.commit().await.unwrap();
                app.store.put(&format!("run:{id}"), &run).await.unwrap();
                app.store
                    .put(&format!("message_meta:{id}"), &json!({"author_id":by}))
                    .await
                    .unwrap();
            }
            let (status, still) = ask("/ack", mine.clone()).await;
            assert_eq!(status, StatusCode::OK, "still asked");
            assert!(still["spoke"]["seq"].as_i64().unwrap() > 0, "{still}");
            assert!(still["spoke"]["age"].as_u64().unwrap() < 60, "{still}");
            let first = still["spoke"]["seq"].clone();
            let rows = app.store.chat_page(&sid, 0, 50).await.unwrap();
            let of = |id: &str| {
                let rows = rows["messages"].as_array().unwrap();
                rows.iter().find(|row| row["run_id"] == id).unwrap()["seq"].clone()
            };
            assert_eq!(first, of("m1"), "not an automation's or another person's");
            assert_eq!(ask("/result", other).await.0, StatusCode::CONFLICT);
            let done = json!({"page":"page-1","id":call["id"],"output":{"tab":1,"url":"https://shop.example/"}});
            assert_eq!(ask("/result", done).await.0, StatusCode::OK);
            assert_eq!(
                ask("/ack", mine).await.0,
                StatusCode::CONFLICT,
                "answered already"
            );
        };
        let (result, ()) = tokio::join!(act("p1", open.clone()), person);
        assert_eq!(result["status"], "success");
        assert_eq!(result["output"]["tab"], 1);
        let link = result["output"]["page_link"].as_str().unwrap();
        let tab = format!("pageChat={sid}&pageTab=1&page=https%3A%2F%2Fshop.example%2F");
        assert_eq!(
            link,
            format!("http://127.0.0.1:4567/agent/shared_default/browser?{tab}")
        );
        assert_eq!(result["source_kind"], "untrusted_browser_observation");
        // The same call again, after a restart of the loop, finds what was done.
        assert_eq!(act("p1", open).await["output"], result["output"]);

        // A call that failed on the page names its cause in one fixed word, never in the page's own.
        for (pending, kind, known) in [
            ("k1", json!("page_no_tab"), "page_no_tab"),
            ("k2", json!("shop.example is down"), "page_unknown"),
        ] {
            let person = async {
                let call = ask("", page.clone()).await.1["call"].clone();
                let mut mine = json!({"page":"page-1","id":call["id"]});
                assert_eq!(ask("/ack", mine.clone()).await.0, StatusCode::OK);
                mine["error"] = json!("No such tab at shop.example");
                mine["kind"] = kind;
                assert_eq!(ask("/result", mine).await.0, StatusCode::OK);
            };
            let (result, ()) = tokio::join!(act(pending, json!({"action":"read"})), person);
            assert_eq!(result["status"], "failed", "{result}");
            assert_eq!(result["error_kind"], known, "{result}");
        }

        // A picture becomes a file of the reply, and only when it is one.
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        for (pending, image, mime, kept) in [
            ("s1", png, "image/png", true),
            ("s2", png, "image/jpeg", false),
            ("s3", "PHN2Zz4=", "image/png", false),
        ] {
            let person = async {
                let call = ask("", page.clone()).await.1["call"].clone();
                let mut mine = json!({"page":"page-1","id":call["id"]});
                assert_eq!(ask("/ack", mine.clone()).await.0, StatusCode::OK);
                mine["output"] =
                    json!({"tab":1,"url":"https://shop.example/","image":image,"mime":mime});
                assert_eq!(ask("/result", mine).await.0, StatusCode::OK);
            };
            let look = json!({"action":"screenshot","label":"Home"});
            let (result, ()) = tokio::join!(act(pending, look.clone()), person);
            assert!(result["output"]["image"].is_null(), "{pending}");
            assert_eq!(result["attachment_error"].is_null(), kept, "{pending}");
            if kept {
                // With these the run hands the picture to the model (engine `runtime/images.rs`).
                let file = &result["attachment"];
                assert_eq!(file["name"], "Home.png");
                assert_eq!(file["media_type"], "image/png");
                assert!(file["id"].is_string() && file["sha256"].is_string());
                let files = app.store.get("reply_attachments:run").await.unwrap();
                let again = act(pending, look).await;
                assert_eq!(again["attachment"], result["attachment"], "done once");
                let now = app.store.get("reply_attachments:run").await.unwrap();
                assert_eq!(files, now);
            } else {
                assert!(result["attachment"].is_null(), "{pending}");
            }
        }

        // A page that failed after touching the website leaves the outcome open.
        let person = async {
            let call = ask("", page.clone()).await.1["call"].clone();
            ask("/ack", json!({"page":"page-1","id":call["id"]})).await;
            let failed = json!({"page":"page-1","id":call["id"],"error":"it broke","started":true});
            assert_eq!(ask("/result", failed).await.0, StatusCode::OK);
        };
        let (result, ()) = tokio::join!(act("p2", json!({"action":"read"})), person);
        assert_eq!(result["status"], "uncertain");

        // The person stops the run while they are still being asked: the page may not go on.
        let cancel = CancellationToken::new();
        let call = tools::native::Call {
            sid: &sid,
            run_id: "run",
            generation: "",
            pending_id: "p3",
        };
        let click = json!({"action":"click","ref":1});
        let person = async {
            let call = ask("", page.clone()).await.1["call"].clone();
            let mine = json!({"page":"page-1","id":call["id"]});
            assert_eq!(ask("/ack", mine.clone()).await.0, StatusCode::OK);
            cancel.cancel();
            mine
        };
        let (result, mine) = tokio::join!(
            page_action(&app, call, &click, None, cancel.clone()),
            person
        );
        assert_eq!(result.unwrap()["status"], "failed");
        assert_eq!(ask("/ack", mine).await.0, StatusCode::CONFLICT);
    }

    /// With the app closed a call waits as long as the agent's setting says, then ends with nothing
    /// done; the run's next one does not wait again until the app is back.
    #[tokio::test]
    async fn a_call_ends_well_when_the_app_stays_closed() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        crate::runtime_tests::enable_ability(&app, "browser_control").await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let store = app.store.for_agent("shared_default").await.unwrap();
        let mut settings = store.agent_abilities_for("shared_default").await.unwrap();
        let revision = settings["revision"].as_u64().unwrap();
        settings["settings"][rules::SERVER_ABILITY] =
            json!({"browser":"page","allow_sites":"shop.example","app_wait_minutes":3});
        store
            .save_agent_abilities(&settings, revision)
            .await
            .unwrap();
        let act = |run_id: &'static str, pending_id: &'static str| {
            let (app, sid) = (app.clone(), sid.clone());
            async move {
                let call = tools::native::Call {
                    sid: &sid,
                    run_id,
                    generation: "",
                    pending_id,
                };
                let read = json!({"action":"read"});
                page_action(&app, call, &read, None, CancellationToken::new())
                    .await
                    .unwrap()
            }
        };
        let prefix = rules::page::calls("admin", "shared_default");
        // Does `then` to the one call in line.
        let waiting = |then: fn(&mut Value)| {
            let (app, prefix) = (app.clone(), prefix.clone());
            async move {
                loop {
                    let calls = app.store.list(&prefix).await.unwrap();
                    let open = |call: &&Value| call["state"] == "pending";
                    if let Some(mut call) = calls.iter().find(open).cloned() {
                        let key = format!("{prefix}{}", call["id"].as_str().unwrap());
                        let waits =
                            call["until"].as_u64().unwrap() - call["created"].as_u64().unwrap();
                        assert_eq!(waits, 180);
                        then(&mut call);
                        app.store.put(&key, &call).await.unwrap();
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
        };
        let over = |call: &mut Value| call["until"] = json!(1);
        let (closed, ()) = tokio::join!(act("one", "a"), waiting(over));
        assert_eq!(closed["status"], "failed");
        assert!(closed["app_closed"] == true && closed["no_effect"] == true);
        assert!(closed["output"].as_str().unwrap().contains("for 3 minutes"));
        assert!(app.store.list(&prefix).await.unwrap().is_empty());
        let again = tokio::time::timeout(Duration::from_secs(5), act("one", "b")).await;
        assert_eq!(again.unwrap()["app_closed"], true, "the same run");
        // The next run waits again, and the first result of the chat asks to keep the app open.
        let done = |call: &mut Value| {
            call["state"] = json!("replied");
            call["output"] = json!({"tab":1,"text":"Hello"});
        };
        let (first, ()) = tokio::join!(act("two", "c"), waiting(done));
        assert!(first["keep_open_note"]
            .as_str()
            .unwrap()
            .contains("3 minutes"));
        assert!(first["app_closed"].is_null());
        let (second, ()) = tokio::join!(act("two", "d"), waiting(done));
        assert_eq!(second["status"], "success");
        assert!(second["keep_open_note"].is_null(), "asked once in a chat");
        // With the other setting the run goes on in the server browser, and only that run.
        let run = crate::runtime_tests::queued(&app, &sid).await;
        let run: &'static str = Box::leak(run.into_boxed_str());
        let mut settings = store.agent_abilities_for("shared_default").await.unwrap();
        let revision = settings["revision"].as_u64().unwrap();
        settings["settings"][rules::SERVER_ABILITY]["browser"] = json!("page_server");
        store
            .save_agent_abilities(&settings, revision)
            .await
            .unwrap();
        use access::browser_choice::Browser;
        assert_eq!(chat_browser(&app, &sid).await.unwrap(), Browser::Page);
        // Who may not use the server browser does not go there.
        use crate::runtime_tests::set_tool_permission;
        set_tool_permission(&app, "browser_read", access::Permission::Off).await;
        let (stays, ()) = tokio::join!(act("four", "n"), waiting(over));
        assert!(stays["app_closed"] == true && stays["moved_to"].is_null());
        assert_eq!(chat_browser(&app, &sid).await.unwrap(), Browser::Page);
        set_tool_permission(&app, "browser_read", access::Permission::Auto).await;
        let (went, ()) = tokio::join!(act(run, "m"), waiting(over));
        assert_eq!(went["moved_to"], "server", "{went}");
        assert!(went["no_effect"] == true && went["app_closed"].is_null());
        assert_eq!(chat_browser(&app, &sid).await.unwrap(), Browser::Server);
        let decided = |run_id: &'static str| {
            let (app, sid) = (app.clone(), sid.clone());
            async move {
                let call = tools::native::Call {
                    sid: &sid,
                    run_id,
                    generation: "",
                    pending_id: "none",
                };
                decided_browser(&app, call).await.unwrap()
            }
        };
        assert_eq!(decided(run).await, Ok(Browser::Server));
        assert!(decided("another").await.is_err(), "only the run that went");
        // Set aside for the chat's next run, it takes the server browser with it.
        let set_aside = |parked: bool| {
            let app = app.clone();
            async move {
                let mut doc = app.store.get(&key("run", run)).await.unwrap().unwrap();
                doc["parked"] = json!(parked);
                app.store.put(&key("run", run), &doc).await.unwrap();
            }
        };
        set_aside(true).await;
        assert_eq!(chat_browser(&app, &sid).await.unwrap(), Browser::Page);
        set_aside(false).await;
        assert_eq!(chat_browser(&app, &sid).await.unwrap(), Browser::Server);
        // Brought back by the person: every call of its next step hears so, later ones don't.
        let place = format!("{}{sid}", access::browser_choice::CHAT_RECORD);
        let back = access::browser_choice::back_record(run, Browser::Page, 1);
        app.store.put(&place, &back).await.unwrap();
        assert_eq!(chat_browser(&app, &sid).await.unwrap(), Browser::Page);
        assert!(decided("another").await.is_err());
        for _ in 0..2 {
            let heard = decided(run).await;
            assert_eq!(heard, Err(access::browser_choice::BACK), "the same step");
        }
        let mut next = app.store.get(&key("run", run)).await.unwrap().unwrap();
        next["model_turn"] = json!(next["model_turn"].as_u64().unwrap_or(0) + 1);
        app.store.put(&key("run", run), &next).await.unwrap();
        let heard = decided(run).await;
        assert_ne!(heard, Err(access::browser_choice::BACK), "the next step");
        assert!(app.store.get(&place).await.unwrap().is_none());
        let went = access::browser_choice::away_record(run, 1);
        app.store.put(&place, &went).await.unwrap();
        let mut ended = app.store.get(&key("run", run)).await.unwrap().unwrap();
        ended["status"] = json!("completed");
        app.store.put(&key("run", run), &ended).await.unwrap();
        assert_eq!(chat_browser(&app, &sid).await.unwrap(), Browser::Page);
        // A page that takes the call as the wait ends keeps it; one nobody took is gone for good.
        for (state, gone) in [("claimed", false), ("offered", true), ("pending", true)] {
            let key = format!("{prefix}{state}");
            let call = json!({"id":state,"state":state});
            app.store.put(&key, &call).await.unwrap();
            assert_eq!(withdraw_unclaimed(&app.store, &key).await.unwrap(), gone);
            assert_eq!(
                app.store.get(&key).await.unwrap().is_none(),
                gone,
                "{state}"
            );
            still_waiting(&app.store, &key, 5).await.unwrap();
            app.store.delete(&key).await.unwrap();
        }
        // An app about to restart does not wait for the person.
        let stop = |_: &mut Value| {};
        let restart = async {
            waiting(stop).await;
            app.ready.store(false, std::sync::atomic::Ordering::Release);
        };
        let (cut, ()) = tokio::join!(act("three", "e"), restart);
        assert!(
            cut["no_effect"] == true && cut["app_closed"].is_null(),
            "{cut}"
        );
    }

    /// The page hears where the person may go with the agent, a visit elsewhere is refused here too,
    /// and Unrestricted never counts for a visitor.
    #[tokio::test]
    async fn the_page_keeps_to_the_sites_of_the_agent() {
        use axum::{body::Body, http::Request};
        use tower::ServiceExt;
        let (_root, app) = crate::runtime_tests::fixture().await;
        crate::runtime_tests::enable_ability(&app, "browser_control").await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let token = crate::runtime_tests::new_cookie();
        let generation =
            app.store.account_by_id("admin").await.unwrap().unwrap()["generation"].clone();
        app.store
            .put_account_doc(
                &format!("auth:{}", digest(&json!(token))),
                &json!({"user_id":"admin","generation":generation,"csrf":"c","expires":now()+3600}),
            )
            .await
            .unwrap();
        let ask = |path: &'static str, body: Vec<u8>| {
            let request = Request::post(format!("/api/v3/browser/page/{path}"))
                .header("cookie", format!("v3_session={token}"))
                .header("x-csrf-token", "c")
                .header("x-browser-agent", "shared_default")
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap();
            let app = app.clone();
            async move {
                let response = crate::api::router(app).oneshot(request).await.unwrap();
                assert_eq!(response.status(), StatusCode::OK, "{path}");
                axum::body::to_bytes(response.into_body(), 1 << 20)
                    .await
                    .unwrap()
            }
        };
        let rules_for = |session: &str| {
            let asked = ask("rules", json!({"session":session}).to_string().into_bytes());
            async move { serde_json::from_slice::<Value>(&asked.await).unwrap() }
        };
        let save = |saved: Value| {
            let app = app.clone();
            async move {
                let store = app.store.for_agent("shared_default").await.unwrap();
                let mut settings = store.agent_abilities_for("shared_default").await.unwrap();
                let revision = settings["revision"].as_u64().unwrap();
                settings["settings"][rules::SERVER_ABILITY] = saved;
                store
                    .save_agent_abilities(&settings, revision)
                    .await
                    .unwrap();
                settings
            }
        };
        save(json!({"browser":"page","allow_sites":"shop.example","block_sites":"bad.example"}))
            .await;
        let store = app.store.for_user("admin").await.unwrap();
        grant_site(&store, &rules::grants::chat_key(&sid), "news.example", 3600)
            .await
            .unwrap();
        let answer = |sites: Value, any: bool| json!({"unrestricted":any,"sites":sites,"blocked":["bad.example"],"sign_ins":false});
        assert_eq!(rules_for("").await, answer(json!(["shop.example"]), false));
        assert_eq!(
            rules_for(&sid).await,
            answer(json!(["shop.example", "news.example"]), false)
        );
        let visit = |url: &'static str| {
            let about = json!({"method":"GET","url":url,"headers":[["upgrade-insecure-requests","1"]],"chats":[]}).to_string();
            let mut packet = u32::try_from(about.len()).unwrap().to_be_bytes().to_vec();
            packet.extend_from_slice(about.as_bytes());
            let asked = ask("hop", packet);
            async move { serde_json::from_slice::<Value>(&asked.await[4..]).unwrap() }
        };
        let refused = json!({"error":"not_allowed"});
        assert_eq!(visit("https://other.example/").await, refused);
        // Another chat's site counts only for a visit that names that chat.
        assert_eq!(visit("https://news.example/").await, refused);

        let on = save(json!({"browser":"page","unrestricted":true,"allow_sites":"shop.example","block_sites":"bad.example"})).await;
        assert_eq!(rules_for("").await, answer(json!(["shop.example"]), true));
        assert_eq!(visit("https://www.bad.example/").await, refused);
        let any = |user: String| {
            let (app, on) = (app.clone(), on.clone());
            async move { any_site(&app.store, &user, "shared_default", &on).await }
        };
        assert!(any("admin".into()).await.unwrap());
        let guest = app.store.create_guest_account().await.unwrap();
        let guest = guest["user_id"].as_str().unwrap().to_owned();
        assert!(!any(guest).await.unwrap_or(false));
        // The app's own address is still asked for by name.
        let own = blocked_hosts().remove(0);
        assert!(asked_against(vec![], &own, true).is_empty());
        assert!(rules::any_site(&asked_against(
            vec![],
            "other.example",
            true
        )));
    }

    /// An agent's own browser never reads where the person may go, and the chat on a website has no
    /// use for the app's own live connections, which go by the sign-in cookie.
    #[test]
    fn page_routes_refuse_agent_browser_credentials() {
        use crate::api::credential_routes::{agent_browser_may_read, widget_may};
        assert!(!agent_browser_may_read(Some("/api/v3/browser/page/rules")));
        let connect = Some("/api/v3/browser/page/socket");
        assert!(!widget_may(&axum::http::Method::GET, connect));
    }

    /// Restricted credentials never answer the Allow site panel.
    #[test]
    fn site_request_route_refuses_widget_and_agent_browser_credentials() {
        use crate::api::credential_routes::{agent_browser_may_read, widget_may};
        let path = "/api/v3/browser/site-request";
        for method in [axum::http::Method::GET, axum::http::Method::POST] {
            assert!(!widget_may(&method, Some(path)), "{method}");
        }
        assert!(!agent_browser_may_read(Some(path)));
    }

    #[tokio::test]
    async fn unanswered_site_requests_stay_few() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        for n in 0..LIVE_ASKS + 5 {
            ask(&app.store, "shared_default", &format!("site{n}.test"))
                .await
                .unwrap();
        }
        let kept = app.store.list(CONSENTS).await.unwrap();
        assert_eq!(kept.len(), LIVE_ASKS);
    }

    #[tokio::test]
    async fn a_device_lasts_only_as_long_as_the_sign_in_that_linked_it() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let (key, identity) = sign_in(&app).await;
        let device = linked_device(&app, &identity).await;
        assert!(admit(&app, &device).await.is_ok());
        assert_eq!(device_list(&app.store, "admin").await.unwrap().len(), 1);
        // Signing out deletes the sign-in: the device is refused and forgotten.
        app.store.delete_account_doc(&key).await.unwrap();
        let refused = admit(&app, &device).await.err().unwrap();
        assert_eq!(refused.0, StatusCode::UNAUTHORIZED);
        assert!(device_list(&app.store, "admin").await.unwrap().is_empty());
        // A password change moves the account to a new generation.
        let (key, identity) = sign_in(&app).await;
        let device = linked_device(&app, &identity).await;
        assert!(admit(&app, &device).await.is_ok());
        app.store
            .put_account_doc(
                &key,
                &json!({"generation":"before-password-change","expires":now() + 3600}),
            )
            .await
            .unwrap();
        assert!(admit(&app, &device).await.is_err());
    }

    #[tokio::test]
    async fn queued_calls_tell_the_extension_which_hosts_it_never_acts_on() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let (_, identity) = sign_in(&app).await;
        let device = linked_device(&app, &identity).await;
        let app_host = blocked_hosts();
        assert_eq!(app_host.len(), 1);
        // One call queued with its blocked hosts, one queued before they existed.
        for (n, blocked) in [(1u64, json!(["app.example"])), (2, Value::Null)] {
            let id = format!("{n:064x}");
            app.store
                .put(
                    &format!("{CALLS}admin:{id}"),
                    &json!({"id":id,"session":"s","args":{"action":"read"},"sites":["example.com"],
                        "blocked_hosts":blocked,"state":"pending","created":now() + n}),
                )
                .await
                .unwrap();
            let offered = next(State(app.clone()), device.clone()).await.unwrap().0;
            let call = &offered["call"];
            assert_eq!(call["sites"], json!(["example.com"]));
            let expected = if blocked.is_null() {
                json!(&app_host)
            } else {
                blocked
            };
            assert_eq!(call["blocked_hosts"], expected, "{call}");
        }
    }

    #[tokio::test]
    async fn only_the_callers_own_live_extension_may_frame_the_chat() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let (key, identity) = sign_in(&app).await;
        let mut device = linked_device(&app, &identity).await;
        let own = "moz-extension://11111111-2222-3333-4444-555555555555";
        // Not known until the device names its address in a poll.
        assert!(!own_extension(&app.store, "admin", own).await.unwrap());
        device.insert(ORIGIN_HEADER, own.parse().unwrap());
        queue_read(&app, 1).await;
        next(State(app.clone()), device.clone()).await.unwrap();
        assert!(own_extension(&app.store, "admin", own).await.unwrap());
        // Another account, and another install, are refused.
        assert!(!own_extension(&app.store, "someone", own).await.unwrap());
        let other = "moz-extension://99999999-2222-3333-4444-555555555555";
        assert!(!own_extension(&app.store, "admin", other).await.unwrap());
        // A website can never become a framer, even named by a linked device.
        device.insert(ORIGIN_HEADER, "https://evil.test".parse().unwrap());
        queue_read(&app, 2).await;
        next(State(app.clone()), device.clone()).await.unwrap();
        assert!(!own_extension(&app.store, "admin", "https://evil.test")
            .await
            .unwrap());
        // Signing out ends it at once, before the device next polls.
        device.insert(ORIGIN_HEADER, own.parse().unwrap());
        queue_read(&app, 3).await;
        next(State(app.clone()), device.clone()).await.unwrap();
        assert!(own_extension(&app.store, "admin", own).await.unwrap());
        app.store.delete_account_doc(&key).await.unwrap();
        assert!(!own_extension(&app.store, "admin", own).await.unwrap());
    }

    #[tokio::test]
    async fn the_panel_names_only_a_linked_extension_as_its_framer() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let (_, identity) = sign_in(&app).await;
        let mut device = linked_device(&app, &identity).await;
        let own = "chrome-extension://abcdefghijklmnopabcdefghijklmnop";
        device.insert(ORIGIN_HEADER, own.parse().unwrap());
        queue_read(&app, 1).await;
        next(State(app.clone()), device).await.unwrap();
        for (who, origin, framer) in [
            (Some(identity.clone()), own, own),
            (Some(identity.clone()), "https://evil.test", "'none'"),
            (Some(identity), "", "'none'"),
            (None, own, "'none'"),
        ] {
            let named = panel_framer(&app.store, who.as_ref(), origin)
                .await
                .unwrap();
            assert_eq!(named, framer);
        }
    }

    #[tokio::test]
    async fn the_extension_gets_the_agents_own_name_and_colour() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let store = app.store.for_agent("shared_default").await.unwrap();
        sqlx::query(
            "UPDATE agents SET name='Nova',avatar_color='#0a7d55' WHERE id='shared_default'",
        )
        .execute(&store.agent_pool)
        .await
        .unwrap();
        let look = agent_look(&app, "shared_default").await;
        assert_eq!(look["name"], "Nova");
        assert_eq!(look["color"], "#0a7d55");
        // An agent that cannot be read has no look, and that is not an error.
        assert_eq!(agent_look(&app, "no-such-agent").await, Value::Null);
        // The queued look reaches the extension; a call queued without one still works.
        assert_eq!(offer(&json!({"look":look}), None)["look"]["name"], "Nova");
        assert_eq!(offer(&json!({}), None)["look"], Value::Null);
    }

    #[tokio::test]
    async fn only_a_browser_sign_in_gets_link_codes_and_they_stay_few() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        // A chat widget's credential is not a browser sign-in.
        let widget = json!({"_user_id":"admin","_auth_key":"embed:credential:fixture"});
        let refused = link_code(State(app.clone()), Extension(widget), Json(json!({})))
            .await
            .err()
            .unwrap();
        assert_eq!(refused.0, StatusCode::FORBIDDEN);
        app.store
            .put(
                &format!("{LINKS}expired"),
                &json!({"key":format!("{LINKS}expired"),"user":"someone","expires":1}),
            )
            .await
            .unwrap();
        let (_, identity) = sign_in(&app).await;
        let mut codes = Vec::new();
        for _ in 0..5 {
            let issued = link_code(
                State(app.clone()),
                Extension(identity.clone()),
                Json(json!({})),
            )
            .await
            .unwrap()
            .0;
            codes.push(issued["code"].as_str().unwrap().to_owned());
        }
        let live = app.store.list(LINKS).await.unwrap();
        assert_eq!(live.len(), LIVE_CODES);
        assert!(live.iter().all(|doc| doc["user"] == "admin"));
        // The newest code still links; the oldest was dropped.
        assert!(link(State(app.clone()), Json(json!({"code":codes[4]})))
            .await
            .is_ok());
        assert!(link(State(app.clone()), Json(json!({"code":codes[0]})))
            .await
            .is_err());
    }
}

/// Why a stored test sign-in no longer holds for a call in `run_id` at `now`: made in another
/// run, or expired (within five seconds of its end); `None` while it holds.
/// "1 hour", "8 hours".
fn plural_hours(hours: u64) -> String {
    if hours == 1 {
        "1 hour".to_owned()
    } else {
        format!("{hours} hours")
    }
}

/// Whether the run's current step holds a Diagnostics `test_login` that has not finished.
fn login_in_step(run: &Value) -> bool {
    run["batch"].as_array().is_some_and(|items| {
        items
            .iter()
            .any(|item| item["pending"]["name"] == "test_login" && item["state"] != "done")
    })
}

fn persona_ended(persona: &Value, run_id: &str, now: u64) -> Option<&'static str> {
    if persona["run_id"] != run_id {
        return Some("belongs to another run");
    }
    if persona["expires_at"].as_u64().unwrap_or(0) <= now + 5 {
        return Some("has expired");
    }
    None
}

#[cfg(test)]
mod persona_ended_tests {
    use super::{login_in_step, persona_ended};

    /// A browser call waits only while a test_login of its own step is unfinished.
    #[test]
    fn a_test_login_in_the_step_holds_the_wait() {
        let step = |state: &str| {
            serde_json::json!({"batch":[{"pending":{"name":"test_login"},"state":state},
                {"pending":{"name":"browser_read"},"state":"executing"}]})
        };
        assert!(login_in_step(&step("executing")));
        assert!(!login_in_step(&step("done")));
        assert!(!login_in_step(&serde_json::json!({"batch":null})));
    }
    use serde_json::json;

    /// A test sign-in holds only in its own run before it expires, and says why otherwise.
    #[test]
    fn a_test_sign_in_ends_with_its_run_or_expiry() {
        let persona = json!({"run_id":"r1","expires_at":1000});
        assert_eq!(persona_ended(&persona, "r1", 900), None);
        assert_eq!(
            persona_ended(&persona, "r2", 900),
            Some("belongs to another run")
        );
        assert_eq!(persona_ended(&persona, "r1", 996), Some("has expired"));
    }
}
