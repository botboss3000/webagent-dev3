//! Validation of the trusted authority the worker supplies and of the model's arguments,
//! before any browser effect: ported rule for rule (and message for message) from the
//! Python Browser Control adapter.
use super::url::{parse_qsl, urlencode, urlsplit, urlunsplit, Invalid};
use super::SITE_NOT_ALLOWED;
use super::{now, Fault, KEYS, MAX_READ_OFFSET, MAX_SCROLL, MAX_SITE_COOKIES, MAX_STEPS};
use super::{COLOR_SCHEMES, REDUCED_MOTION, VIEWPORTS};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::path::Path;
use webagent_browser::pages::open_in_drafts;
pub use webagent_browser::pages::Pages;

/// URL parameters the app itself writes. Invite and embed authentication parameters stay
/// excluded.
const APP_PARAMS: [&str; 13] = [
    "agent",
    "agentScope",
    "agentView",
    "appView",
    "article",
    "job_id",
    "main",
    "path",
    "session_id",
    "tab",
    "theme",
    "ui_sample",
    "window",
];
pub(crate) const READ_ACTIONS: [&str; 17] = [
    "allowed_sites",
    "animations",
    "close",
    "delay",
    "display_preferences",
    "keyboard",
    "measure",
    "mutations",
    "navigate",
    "performance",
    "pixels",
    "preview",
    "read",
    "screen_size",
    "screenshot",
    "scroll",
    "wait_for",
];
const INPUT_ACTIONS: [&str; 8] = [
    "click",
    "type",
    "press",
    "touch",
    "wheel",
    "pinch",
    "hover",
    "save_login",
];
const WAIT_CONDITIONS: [&str; 6] = [
    "animations_done",
    "hidden",
    "network_idle",
    "quiet",
    "text",
    "visible",
];
const MAX_PIXELS: usize = 20;

impl From<Invalid> for Fault {
    fn from(_: Invalid) -> Self {
        Self::backend("ValueError")
    }
}

/// Whether `value` fully matches `[chars]{low,high}`, counted in characters.
fn shaped(value: &str, low: usize, high: usize, allowed: impl Fn(char) -> bool) -> bool {
    let count = value.chars().count();
    (low..=high).contains(&count) && value.chars().all(allowed)
}

fn lower_id(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-'
}

/// A vault entry name: `[A-Za-z0-9_-]{1,64}`.
#[must_use]
pub fn vault_name(value: &str) -> bool {
    shaped(value, 1, 64, |c| {
        c.is_ascii_alphanumeric() || c == '_' || c == '-'
    })
}

/// Canonical (lower-case, hyphenated) UUID spelling, as private ownership requires.
#[must_use]
pub fn canonical_id(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok_and(|id| id.hyphenated().to_string() == value)
}

/// `scheme://host[:port]` of an http(s) URL (default port left out), or `""` otherwise.
#[must_use]
pub fn origin_of(url: &str) -> String {
    let Ok(parsed) = urlsplit(url) else {
        return String::new();
    };
    let Ok(port) = parsed.port() else {
        return String::new();
    };
    let Some(host) = parsed.hostname() else {
        return String::new();
    };
    if !matches!(parsed.scheme.as_str(), "http" | "https") {
        return String::new();
    }
    let default = if parsed.scheme == "https" { 443 } else { 80 };
    match port {
        Some(port) if port != default => format!("{}://{host}:{port}", parsed.scheme),
        _ => format!("{}://{host}", parsed.scheme),
    }
}

/// A plain https site origin, as the vault stores it.
#[must_use]
pub fn valid_origin(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|value| value.starts_with("https://") && origin_of(value) == value)
}

/// The allow list entry that stands for every public website (Browser Control's Unrestricted).
pub const ANY_SITE: &str = "*";

/// Whether the allow list `sites` opens `host`: listed, or any site is allowed. The app's own
/// address (`app`, its host), what it belongs to and its subdomains open only when listed.
#[must_use]
pub fn site_open(host: &str, app: &str, sites: &[String]) -> bool {
    let within = |a: &str, b: &str| a == b || a.ends_with(&format!(".{b}"));
    host_matches(host, sites)
        || (sites.iter().any(|site| site == ANY_SITE) && !within(host, app) && !within(app, host))
}

/// A pattern covers its host and every subdomain.
#[must_use]
pub fn host_matches(host: &str, patterns: &[String]) -> bool {
    patterns
        .iter()
        .any(|pattern| host == pattern || host.ends_with(&format!(".{pattern}")))
}

fn in_v4(address: u32, network: [u8; 4], prefix: u32) -> bool {
    let network = u32::from_be_bytes(network);
    let mask = u32::MAX.checked_shl(32 - prefix).unwrap_or(0);
    address & mask == network & mask
}

fn in_v6(address: u128, network: [u16; 8], prefix: u32) -> bool {
    let network = network
        .iter()
        .fold(0u128, |acc, part| acc << 16 | u128::from(*part));
    let mask = u128::MAX.checked_shl(128 - prefix).unwrap_or(0);
    address & mask == network & mask
}

/// Python's `ipaddress` `is_global` (3.13 tables): not private, reserved, shared or
/// documentation space; IPv4-mapped IPv6 addresses follow their IPv4 address. Stricter than
/// Python in one place: the NAT64 prefix 64:ff9b::/96 is never global here.
#[must_use]
pub fn is_global(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let address = u32::from(v4);
            let private = [
                ([0, 0, 0, 0], 8),
                ([10, 0, 0, 0], 8),
                ([127, 0, 0, 0], 8),
                ([169, 254, 0, 0], 16),
                ([172, 16, 0, 0], 12),
                ([192, 0, 0, 0], 24),
                ([192, 0, 0, 170], 31),
                ([192, 0, 2, 0], 24),
                ([192, 168, 0, 0], 16),
                ([198, 18, 0, 0], 15),
                ([198, 51, 100, 0], 24),
                ([203, 0, 113, 0], 24),
                ([240, 0, 0, 0], 4),
                ([255, 255, 255, 255], 32),
            ]
            .iter()
            .any(|(network, prefix)| in_v4(address, *network, *prefix))
                && ![[192, 0, 0, 9], [192, 0, 0, 10]]
                    .iter()
                    .any(|network| in_v4(address, *network, 32));
            !in_v4(address, [100, 64, 0, 0], 10) && !private
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_global(IpAddr::V4(mapped));
            }
            let address = u128::from(v6);
            let private = [
                ([0, 0, 0, 0, 0, 0, 0, 1], 128),
                ([0, 0, 0, 0, 0, 0, 0, 0], 128),
                // NAT64 (RFC 6052): a gateway would forward these to the embedded IPv4
                // address, private ones included, so the whole well-known prefix is refused.
                ([0x64, 0xff9b, 0, 0, 0, 0, 0, 0], 96),
                ([0x64, 0xff9b, 1, 0, 0, 0, 0, 0], 48),
                ([0x100, 0, 0, 0, 0, 0, 0, 0], 64),
                ([0x2001, 0, 0, 0, 0, 0, 0, 0], 23),
                ([0x2001, 0xdb8, 0, 0, 0, 0, 0, 0], 32),
                ([0x2002, 0, 0, 0, 0, 0, 0, 0], 16),
                ([0x3fff, 0, 0, 0, 0, 0, 0, 0], 20),
                ([0xfc00, 0, 0, 0, 0, 0, 0, 0], 7),
                ([0xfe80, 0, 0, 0, 0, 0, 0, 0], 10),
            ]
            .iter()
            .any(|(network, prefix)| in_v6(address, *network, *prefix))
                && ![
                    ([0x2001, 1, 0, 0, 0, 0, 0, 1], 128),
                    ([0x2001, 1, 0, 0, 0, 0, 0, 2], 128),
                    ([0x2001, 3, 0, 0, 0, 0, 0, 0], 32),
                    ([0x2001, 4, 0x112, 0, 0, 0, 0, 0], 48),
                    ([0x2001, 0x20, 0, 0, 0, 0, 0, 0], 28),
                    ([0x2001, 0x30, 0, 0, 0, 0, 0, 0], 28),
                ]
                .iter()
                .any(|(network, prefix)| in_v6(address, *network, *prefix));
            !private
        }
    }
}

/// The agent's site lists for the signed-out browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sites {
    pub allow: Vec<String>,
    pub block: Vec<String>,
}

/// A vault value Rust resolved for this call, bound to its own https origin.
#[derive(Debug, Clone)]
pub struct Secret {
    pub value: String,
    pub origin: String,
    /// Typed into a password field only, never where the page shows it in plain letters.
    pub password_only: bool,
}

/// A saved site sign-in: its cookies, recorded steps and sign-in page.
#[derive(Debug, Clone)]
pub struct Site {
    pub origin: String,
    pub cookies: Vec<Value>,
    pub steps: Vec<Value>,
    pub login_url: String,
}

/// The worker-supplied current-caller authority, validated.
#[derive(Debug, Clone)]
pub struct Trusted {
    pub session_id: String,
    pub user_id: String,
    pub agent_id: String,
    /// The app session cookie when signed in; `None` signed out.
    pub cookie: Option<String>,
    /// A test-account browser (Diagnostics `test_login`): the account its cookie signs in as.
    /// `user_id` stays the chat's own caller, who owns the browser folder.
    pub signed_in_as: Option<String>,
    /// The signed-out site lists; `None` signed in.
    pub sites: Option<Sites>,
    /// The app pages a signed-in browser may show; required signed in.
    pub pages: Pages,
    /// `trusted["sites"]` as sent, compared when a browser is reused.
    pub sites_raw: Value,
    pub generation: String,
    pub expires_at: f64,
    pub secrets: BTreeMap<String, Secret>,
    pub site: Option<Site>,
    /// A signed-out browser that shows one page preview and opens nothing else.
    pub preview: Option<Preview>,
    /// A recorder's frame: it only looks at the page being recorded, and never starts or
    /// replaces a browser.
    pub frame: bool,
}

/// The page preview a browser is locked to (docs/page-previews.md).
#[derive(Debug, Clone)]
pub struct Preview {
    /// The preview address, `https://<host>`.
    pub origin: String,
    /// This one look; another look never shares its browser.
    pub look: String,
    /// The link that opens it once; only the call that opens it carries one.
    pub link: Option<String>,
}

impl Preview {
    /// What a running browser must match to be reused.
    #[must_use]
    pub fn key(&self) -> (String, String) {
        (self.origin.clone(), self.look.clone())
    }
}

impl Trusted {
    /// The owner tuple a session process and the worker pool pin to.
    #[must_use]
    pub fn identity(&self) -> (String, String, String, String, Option<String>) {
        (
            self.session_id.clone(),
            self.user_id.clone(),
            self.agent_id.clone(),
            self.generation.clone(),
            self.cookie.clone(),
        )
    }
}

/// The most hosts in one site list, as the app sends them (`SERVER_SITES_MAX` there).
const SITES_MAX: usize = 600;

/// The hosts of a site list; `any` also takes [`ANY_SITE`], which only an allow list may hold.
fn host_list(value: &Value, any: bool) -> Option<Vec<String>> {
    let list = value.as_array().filter(|list| list.len() <= SITES_MAX)?;
    list.iter()
        .map(|host| {
            host.as_str()
                .filter(|host| {
                    (any && *host == ANY_SITE)
                        || shaped(host, 1, 253, |c| {
                            c.is_ascii_lowercase()
                                || c.is_ascii_digit()
                                || matches!(c, '.' | '-' | '_')
                        })
                })
                .map(str::to_owned)
        })
        .collect()
}

fn number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|_| value.is_number())
}

/// Validates the current-caller authority and its bounded lease for the session folder
/// `base`.
///
/// # Errors
/// A rejection naming the first rule broken.
pub fn validate_trusted(base: &Path, trusted: &Value) -> Result<Trusted, Fault> {
    let Value::Object(map) = trusted else {
        return Err(Fault::rejected("Trusted browser authorization required"));
    };
    let text = |key: &str| map.get(key).and_then(Value::as_str);
    let sid = text("session_id")
        .filter(|sid| canonical_id(sid))
        .filter(|sid| base.file_name().and_then(|name| name.to_str()) == Some(*sid))
        .ok_or_else(|| Fault::rejected("Browser session ownership mismatch"))?;
    let user = text("user_id")
        .filter(|user| shaped(user, 1, 64, lower_id))
        .ok_or_else(|| Fault::rejected("Invalid trusted caller"))?;
    let agent = text("agent_id")
        .filter(|agent| shaped(agent, 1, 64, lower_id))
        .ok_or_else(|| Fault::rejected("Invalid trusted agent"))?;
    let cookie = match map.get("cookie") {
        None | Some(Value::Null) => None,
        Some(Value::String(cookie)) if canonical_id(cookie) => Some(cookie.clone()),
        Some(_) => return Err(Fault::rejected("Invalid trusted authentication")),
    };
    let sites_raw = map.get("sites").cloned().unwrap_or(Value::Null);
    let sites = if cookie.is_none() {
        let parsed = sites_raw.as_object().and_then(|sites| {
            if sites.len() != 2 {
                return None;
            }
            Some(Sites {
                allow: host_list(sites.get("allow")?, true)?,
                block: host_list(sites.get("block")?, false)?,
            })
        });
        Some(parsed.ok_or_else(|| Fault::rejected("Invalid trusted site policy"))?)
    } else {
        None
    };
    let pages = match map.get("pages") {
        Some(pages) => Some(
            Pages::from_authority(pages)
                .ok_or_else(|| Fault::rejected("Invalid trusted page rules"))?,
        ),
        None if cookie.is_none() => None,
        None => return Err(Fault::rejected("Invalid trusted page rules")),
    }
    .unwrap_or_default();
    // Only a test-account browser names another account, and only with its cookie.
    let signed_in_as = match map.get("signed_in_as") {
        None | Some(Value::Null) => None,
        Some(Value::String(account))
            if cookie.is_some() && pages.persona && shaped(account, 1, 64, lower_id) =>
        {
            Some(account.clone())
        }
        Some(_) => return Err(Fault::rejected("Invalid trusted test account")),
    };
    let generation = text("generation")
        .filter(|generation| (1..=128).contains(&generation.chars().count()))
        .ok_or_else(|| Fault::rejected("Invalid trusted generation"))?;
    let current = now();
    let expires_at = map
        .get("expires_at")
        .and_then(number)
        .filter(|expires| current < *expires && *expires <= now() + 601.0)
        .ok_or_else(|| Fault::rejected("Browser authorization expired or exceeds lease"))?;
    if map.get("allowed_session_ids") != Some(&Value::Array(vec![Value::from(sid)])) {
        return Err(Fault::rejected(
            "Browser routes require the current session",
        ));
    }
    let secrets = validate_secrets(map.get("secrets"))
        .ok_or_else(|| Fault::rejected("Invalid trusted vault values"))?;
    let site = match map.get("site") {
        None | Some(Value::Null) => None,
        Some(site) => Some(
            validate_site(site)
                .filter(|_| cookie.is_none())
                .ok_or_else(|| Fault::rejected("Invalid trusted site sign-in"))?,
        ),
    };
    let preview = match map.get("preview") {
        None | Some(Value::Null) => None,
        Some(preview) => Some(
            validate_preview(preview)
                .filter(|_| cookie.is_none() && site.is_none() && secrets.is_empty())
                .ok_or_else(|| Fault::rejected("Invalid trusted page preview"))?,
        ),
    };
    Ok(Trusted {
        session_id: sid.to_owned(),
        user_id: user.to_owned(),
        agent_id: agent.to_owned(),
        cookie,
        signed_in_as,
        sites,
        pages,
        sites_raw,
        generation: generation.to_owned(),
        expires_at,
        secrets,
        site,
        preview,
        frame: map.get("frame") == Some(&Value::Bool(true)),
    })
}

fn validate_preview(value: &Value) -> Option<Preview> {
    let origin = value.get("origin").filter(|origin| valid_origin(origin))?;
    let origin = origin.as_str()?.to_owned();
    let look = value["look"].as_str().filter(|look| canonical_id(look))?;
    let link = match value.get("link") {
        None => None,
        Some(link) => Some(
            link.as_str()
                .filter(|link| link.starts_with(&format!("{origin}/open?pass=")))?
                .to_owned(),
        ),
    };
    Some(Preview {
        look: look.to_owned(),
        origin,
        link,
    })
}

fn validate_secrets(value: Option<&Value>) -> Option<BTreeMap<String, Secret>> {
    let Some(value) = value else {
        return Some(BTreeMap::new());
    };
    let entries = value
        .as_object()
        .filter(|entries| entries.len() <= MAX_STEPS)?;
    entries
        .iter()
        .map(|(name, entry)| {
            let entry = entry.as_object()?;
            let password_only = match entry.get("password_only") {
                None => false,
                Some(Value::Bool(true)) => true,
                Some(_) => return None,
            };
            if entry.len() != 2 + usize::from(password_only) || !entry.contains_key("origin") {
                return None;
            }
            let secret = entry
                .get("value")?
                .as_str()
                .filter(|secret| (1..=8192).contains(&secret.chars().count()))?;
            (vault_name(name) && valid_origin(&entry["origin"])).then(|| {
                (
                    name.clone(),
                    Secret {
                        value: secret.to_owned(),
                        origin: entry["origin"].as_str().unwrap_or_default().to_owned(),
                        password_only,
                    },
                )
            })
        })
        .collect()
}

fn validate_site(value: &Value) -> Option<Site> {
    let site = value.as_object()?;
    let origin = site.get("origin").filter(|origin| valid_origin(origin))?;
    let cookies = site.get("cookies")?.as_array().filter(|cookies| {
        cookies.len() <= MAX_SITE_COOKIES && cookies.iter().all(Value::is_object)
    })?;
    let steps = site
        .get("steps")?
        .as_array()
        .filter(|steps| steps.len() <= MAX_STEPS && steps.iter().all(Value::is_object))?;
    let login_url = site
        .get("login_url")?
        .as_str()
        .filter(|url| Some(origin_of(url).as_str()) == origin.as_str())?;
    Some(Site {
        origin: origin.as_str().unwrap_or_default().to_owned(),
        cookies: cookies.clone(),
        steps: steps.clone(),
        login_url: login_url.to_owned(),
    })
}

/// Where a URL may lead: the agent's public sites signed out, or the current session's
/// development routes signed in.
pub enum Scope<'a> {
    SignedIn {
        session_id: &'a str,
        agent_id: &'a str,
        pages: &'a Pages,
    },
    SignedOut {
        sites: &'a Sites,
    },
}

impl Trusted {
    /// The URL scope this authority grants.
    #[must_use]
    pub fn scope(&self) -> Scope<'_> {
        match &self.sites {
            Some(sites) if self.cookie.is_none() => Scope::SignedOut { sites },
            _ => Scope::SignedIn {
                session_id: &self.session_id,
                agent_id: &self.agent_id,
                pages: &self.pages,
            },
        }
    }
}

/// Signed out: a public http(s) URL the agent's site policy allows, normalized. Signed in:
/// a development route (`origin` + route accepted and stripped).
///
/// # Errors
/// A rejection naming the rule; a malformed bracketed host is a `ValueError` failure.
pub fn validate_url(url: &Value, scope: &Scope<'_>, origin: &str) -> Result<String, Fault> {
    let handover = |url| webagent_browser::opens_handover(url, origin);
    if url.as_str().is_some_and(handover) {
        return Err(Fault::rejected(webagent_browser::HANDOVER_REFUSED));
    }
    let sites = match scope {
        Scope::SignedIn {
            session_id,
            agent_id,
            pages,
        } => {
            let route = match url.as_str() {
                Some(text) if text.starts_with(&format!("{origin}/")) => {
                    Value::from(&text[origin.len()..])
                }
                _ => url.clone(),
            };
            return validate_path(&route, session_id, agent_id, pages);
        }
        Scope::SignedOut { sites } => sites,
    };
    let full = || Fault::rejected("Navigate needs a full http or https URL");
    let url = url
        .as_str()
        .filter(|url| (1..=2048).contains(&url.chars().count()))
        .filter(|url| !url.chars().any(|c| (c as u32) < 33) && !url.contains('\\'))
        .ok_or_else(full)?;
    let parsed = urlsplit(url)?;
    let host = parsed.hostname();
    if !matches!(parsed.scheme.as_str(), "http" | "https") || host.is_none() {
        return Err(full());
    }
    if parsed.has_userinfo() {
        return Err(Fault::rejected(
            "URLs with a user name or password are not allowed",
        ));
    }
    let port = parsed
        .port()
        .map_err(|_| Fault::rejected("Invalid URL port"))?;
    if !matches!(port, None | Some(80 | 443)) {
        return Err(Fault::rejected("Only ports 80 and 443 are allowed"));
    }
    let host = host.unwrap_or_default();
    let host = host.trim_end_matches('.');
    // Chrome turns other letters, wide dots and %-codes into another name than the one the site
    // lists are compared with here.
    if !host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
    {
        return Err(Fault::rejected(
            "Write the site's name in plain letters: a name in other letters in its xn-- form",
        ));
    }
    let internal = || Fault::rejected("Private and internal addresses are not allowed");
    if let Ok(ip) = host.parse::<IpAddr>() {
        if !is_global(ip) {
            return Err(internal());
        }
    }
    // The guard checks resolved addresses too; obvious internal names fail early with a
    // clear reason.
    let local: Vec<String> = ["localhost", "local", "internal", "lan", "home.arpa"]
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    if !host.contains('.') || host_matches(host, &local) {
        return Err(internal());
    }
    if host_matches(host, &sites.block) {
        return Err(Fault::refused(
            SITE_NOT_ALLOWED,
            format!("This agent's site policy blocks {host}"),
        ));
    }
    // Only the agent's saved sites and sites approved for this conversation open; an empty
    // list opens nothing, the app's own address included.
    let app = origin_of(origin);
    let app = app.split_once("://").map_or("", |(_, app)| app);
    if !site_open(host, app, &sites.allow) {
        return Err(Fault::refused(
            SITE_NOT_ALLOWED,
            not_allowed(host, &sites.allow),
        ));
    }
    // The app opens only signed in, where its page rules apply; signed out it would offer
    // its sign-in page to whatever credentials the agent can type.
    if app == host {
        return Err(Fault::rejected(APP_SIGNED_OUT));
    }
    let path = if parsed.path.is_empty() {
        "/"
    } else {
        &parsed.path
    };
    Ok(urlunsplit(
        &parsed.scheme,
        &parsed.netloc.to_lowercase(),
        path,
        &parsed.query,
        "",
    ))
}

/// Whether the app's own page route (the `#` part of an `/app` address, without `#`) is the
/// page its allowed `query` names, or the phone chat page when `tab=chat` is allowed. The app
/// moves between pages by this part alone, so the query check does not cover it. A test
/// account's browser opens any page ([`Pages::persona`]).
#[must_use]
pub fn hash_allowed(fragment: &str, query: &[(String, String)], pages: &Pages) -> bool {
    let route = fragment.trim_start_matches('/');
    if pages.persona || route.is_empty() {
        return true;
    }
    if pages.draft {
        return open_in_drafts(route);
    }
    if route == "chat" || route.starts_with("chat/") {
        return pages.allows(&[("tab".to_owned(), "chat".to_owned())]);
    }
    let tab = query
        .iter()
        .find(|(name, _)| name == "tab")
        .map_or(pages.landing_tab.as_str(), |(_, value)| value.as_str());
    // The shell's route for each plain tab (web/shell/legacy-url.js TABS).
    let page = match tab {
        "builds" => "admin/builds",
        "host-admin" => "admin/host-admin",
        "components" => "admin/components",
        "account" | "notifications" | "session-metrics" | "wiki" => tab,
        _ => return false,
    };
    route == page || route.starts_with(&format!("{page}/"))
}

/// `route` as the browser opens it: a draft check shows its own conversation beside the page.
fn beside(route: String, session_id: &str, pages: &Pages) -> String {
    if pages.draft {
        webagent_browser::page::beside_chat(&route, session_id)
    } else {
        route
    }
}

/// Checks an agent's address, `address` being what follows `/agent/`: the app shows the open
/// chat at `<agent>/chat/<session>`. Only the browser's own conversation opens, when the chat
/// page is allowed; an agent's settings pages open to a test account's browser alone.
fn agent_address(
    address: &str,
    query: &[(String, String)],
    session_id: &str,
    pages: &Pages,
) -> Result<(), Fault> {
    let named = |text: &str| {
        shaped(text, 1, 128, |c| {
            c.is_ascii_alphanumeric() || matches!(c, '-' | '_')
        })
    };
    let parts: Vec<&str> = address.split('/').collect();
    let known = matches!(parts[..], [_] | [_, _] | [_, "chat", _])
        && parts.iter().all(|part| named(part))
        && !matches!(parts[..], [_, "mcp" | "a2a"])
        && query
            .iter()
            .all(|(name, _)| APP_PARAMS.contains(&name.as_str()));
    if !known {
        return Err(Fault::rejected("Unsupported agent page"));
    }
    if pages.persona {
        return Ok(());
    }
    if pages.draft && !matches!(parts[..], [_, "chat", _]) {
        let view = parts.get(1).copied().unwrap_or_default();
        return if open_in_drafts(&format!("agents/{}/{view}", parts[0])) {
            Ok(())
        } else {
            Err(closed_in_draft())
        };
    }
    let chat = pages.allows(&[("tab".to_owned(), "chat".to_owned())]);
    match parts[..] {
        [_, "chat", sid] if chat && sid == session_id => Ok(()),
        [_, "chat", _] if chat => Err(Fault::rejected(format!(
            "This browser opens only its own conversation; use session_id={session_id}"
        ))),
        _ => Err(Fault::rejected(format!(
            "{PAGE_BLOCKED} (/agent/{address}): agent settings never open here; config/browser/browser-pages.json lists the pages that do"
        ))),
    }
}

/// The refusal for `host` outside the allowed `sites`, naming them and the next step.
#[must_use]
pub fn not_allowed(host: &str, sites: &[String]) -> String {
    let listed = if sites.iter().any(|site| site == ANY_SITE) {
        "This agent may open any public website, but this app's own address only when it is listed"
            .to_owned()
    } else if sites.is_empty() {
        "This agent has no allowed sites".to_owned()
    } else {
        format!("This agent may only open: {}", sites.join(", "))
    };
    format!("{host} is not allowed. {listed}. Ask the user with request_site if that tool is on; otherwise the agent's owner adds the site under Browser Control, Allowed sites")
}

/// Why a signed-out browser may not open this app.
pub const APP_SIGNED_OUT: &str = "This app opens only in a signed-in browser, and signing agent browsers in is turned off in config/browser/browser-pages.json";
/// The start of the refusal for an app page agent browsers may not use.
pub const PAGE_BLOCKED: &str = "This app page is closed to agent browsers";

/// The refusal for a page a draft check never opens.
fn closed_in_draft() -> Fault {
    Fault::rejected(format!(
        "{PAGE_BLOCKED}: a draft check opens every page except those with passwords, keys, approvals or files; ask the person to look at this one with Live preview"
    ))
}

/// Confines navigation to the fixed development origin, the current session's
/// implemented routes and the allowed app `pages`; returns the normalized route.
///
/// # Errors
/// A rejection naming the rule broken.
pub fn validate_path(
    path: &Value,
    session_id: &str,
    agent_id: &str,
    pages: &Pages,
) -> Result<String, Fault> {
    let invalid = || Fault::rejected("Invalid development route");
    let path = path
        .as_str()
        .filter(|path| (1..=2048).contains(&path.chars().count()))
        .filter(|path| !path.chars().any(|c| (c as u32) < 32) && !path.contains('\\'))
        .ok_or_else(invalid)?;
    let mut parsed = urlsplit(path)?;
    // The site root serves the app, so open it as the app route instead of refusing.
    if parsed.path == "/" && parsed.query.is_empty() {
        parsed.path = "/app".to_owned();
    }
    if !parsed.scheme.is_empty()
        || !parsed.netloc.is_empty()
        || !parsed.fragment.is_empty()
        || !parsed.path.starts_with('/')
        || parsed.path.contains('%')
    {
        return Err(Fault::rejected(
            "Open app pages by their full address with an /app route and no # part, for example https://<app address>/app?tab=<page>",
        ));
    }
    if parsed.path.contains("//")
        || parsed
            .path
            .split('/')
            .any(|part| matches!(part, "." | ".."))
    {
        return Err(invalid());
    }
    let pairs = parse_qsl(&parsed.query);
    let mut query: Vec<(String, String)> = Vec::new();
    for (name, value) in pairs {
        if query.iter().any(|(seen, _)| *seen == name) {
            return Err(Fault::rejected("Duplicate route parameters"));
        }
        query.push((name, value));
    }
    let get = |name: &str| {
        query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    if let Some(address) = parsed.path.strip_prefix("/agent/") {
        agent_address(address, &query, session_id, pages)?;
        let route = urlunsplit("", "", &parsed.path, &urlencode(&query), "");
        return Ok(beside(route, session_id, pages));
    }
    if parsed.path == "/app" {
        if query
            .iter()
            .any(|(name, _)| !APP_PARAMS.contains(&name.as_str()))
        {
            return Err(Fault::rejected(format!(
                "Unsupported app route parameters; allowed: {}",
                APP_PARAMS.join(", ")
            )));
        }
        if query
            .iter()
            .any(|(_, value)| !(1..=256).contains(&value.chars().count()))
        {
            return Err(Fault::rejected("Invalid app route parameter"));
        }
        let kebab = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        if !shaped(get("tab").unwrap_or("chat"), 1, 40, kebab) {
            return Err(Fault::rejected("Unsupported development page"));
        }
        // The browser signs in as the caller, whose other conversations may hold their own
        // approvals: it opens only the conversation it belongs to.
        let hex_id = |c: char| c.is_ascii_hexdigit() || c == '-';
        if get("session_id").is_some_and(|sid| !shaped(sid, 36, 36, hex_id)) {
            return Err(Fault::rejected("Invalid chat session id"));
        }
        // A test account's browser uses the app as that account: its own conversations and
        // agents, any page; the app refuses what the account may not see.
        if pages.persona {
            if !shaped(get("agentView").unwrap_or("config"), 1, 40, lower_id) {
                return Err(Fault::rejected("Unsupported agent view"));
            }
            return Ok(urlunsplit("", "", &parsed.path, &urlencode(&query), ""));
        }
        if get("session_id").is_some_and(|sid| sid != session_id) {
            return Err(Fault::rejected(format!(
                "This browser opens only its own conversation; use session_id={session_id}"
            )));
        }
        // A draft check looks at any agent's pages and the administrator pages, view-only.
        if pages.draft {
            let page = match get("tab").unwrap_or_default() {
                "app" => format!("admin/{}", get("appView").unwrap_or_default()),
                "host-admin" => "admin/host-admin".to_owned(),
                tab => tab.to_owned(),
            };
            if !shaped(get("agentView").unwrap_or("config"), 1, 40, lower_id) {
                return Err(Fault::rejected("Unsupported agent view"));
            }
            if !open_in_drafts(&page) {
                return Err(closed_in_draft());
            }
            let route = urlunsplit("", "", &parsed.path, &urlencode(&query), "");
            return Ok(beside(route, session_id, pages));
        }
        if get("agent").is_some_and(|agent| agent != agent_id) {
            return Err(Fault::rejected("Another agent is unavailable"));
        }
        if !shaped(get("agentView").unwrap_or("config"), 1, 40, lower_id) {
            return Err(Fault::rejected("Unsupported agent view"));
        }
        let has_session = get("session_id").is_some();
        // Without a tab the app opens its first main page; open the allowed landing page.
        if get("tab").is_none() {
            query.insert(0, ("tab".into(), pages.landing_tab.clone()));
        }
        if !pages.allows(&query) {
            let named: Vec<String> = query
                .iter()
                .filter(|(name, value)| {
                    ["tab", "agentView", "agentScope", "appView"].contains(&name.as_str())
                        && shaped(value, 1, 40, lower_id)
                })
                .map(|(name, value)| format!("{name}={value}"))
                .collect();
            return Err(Fault::rejected(format!(
                "{PAGE_BLOCKED} ({}): agent settings, Administrator, Account, Builds and Host Admin pages never open here; config/browser/browser-pages.json lists the pages that do",
                named.join("&")
            )));
        }
        // Avoid an unconstrained restored conversation on a bare app route.
        if !has_session {
            query.push(("session_id".into(), session_id.to_owned()));
        }
        return Ok(urlunsplit("", "", &parsed.path, &urlencode(&query), ""));
    }
    if !query.is_empty() {
        return Err(Fault::rejected(
            "API navigation does not accept query parameters",
        ));
    }
    if parsed.path == "/api/v3/auth/me" {
        return Ok(parsed.path);
    }
    // A test account's browser reads any app API route; the app answers for that account.
    if pages.persona && parsed.path.starts_with("/api/v3/") {
        return Ok(parsed.path);
    }
    let prefix = format!("/api/v3/sessions/{session_id}");
    if [
        prefix.clone(),
        format!("{prefix}/abilities"),
        format!("{prefix}/mode"),
    ]
    .contains(&parsed.path)
    {
        return Ok(parsed.path);
    }
    if let Some(run) = parsed
        .path
        .strip_prefix(&format!("{prefix}/runs/"))
        .and_then(|rest| rest.strip_suffix("/diagnostics"))
    {
        if shaped(run, 36, 36, |c| {
            c.is_ascii_digit() || ('a'..='f').contains(&c) || c == '-'
        }) && canonical_id(run)
        {
            return Ok(parsed.path);
        }
    }
    // The new UI and its settings open only to a test-account browser, which the app then
    // answers for; no other signed-in browser may load them.
    if pages.persona
        && ["/web/", "/config/web/"]
            .iter()
            .any(|prefix| parsed.path.starts_with(prefix))
    {
        return Ok(parsed.path);
    }
    if !parsed.path.starts_with("/api/") {
        return Err(Fault::rejected(
            "The browser opens app pages (/app?...) only; read source files such as CSS or JS with file_read",
        ));
    }
    // Name the mismatch: a URL for another session is the most common cause of this refusal,
    // and an agent that can see both ids can fix it in one step instead of retrying blindly.
    if let Some(rest) = parsed.path.strip_prefix("/api/v3/sessions/") {
        if let Some((other, _)) = rest.split_once('/') {
            if other != session_id && canonical_id(other) {
                return Err(Fault::rejected(format!(
                    "This browser reads only its own session: the URL names {other} but the current session is {session_id}; use {session_id}",
                )));
            }
        }
    }
    Err(Fault::rejected("Unsupported current-session read route"))
}

fn is_int(value: &Value) -> bool {
    value.is_i64() || value.is_u64()
}

fn int_in(value: &Value, low: i64, high: i64) -> bool {
    value
        .as_i64()
        .is_some_and(|value| (low..=high).contains(&value))
}

fn blank(value: Option<&Value>) -> bool {
    matches!(value, None | Some(Value::Null)) || value == Some(&Value::from(""))
}

/// Python truthiness of an optional JSON value.
pub(crate) fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(items)) => !items.is_empty(),
        Some(Value::Number(number)) => number.as_f64() != Some(0.0),
        Some(Value::Bool(true)) => true,
    }
}

/// The arguments each action takes besides `action`.
fn permitted(action: &str) -> &'static [&'static str] {
    match action {
        "navigate" => &["url", "signed_in"],
        "preview" => &["variant", "preview_session"],
        "read" => &["selector", "offset"],
        "delay" => &["ms"],
        "click" => &["selector"],
        "type" => &["selector", "text", "vault", "totp"],
        "save_login" => &["origin"],
        "screen_size" => &["preset"],
        "keyboard" => &["height"],
        "measure" => &["selector", "offset", "styles"],
        "pixels" => &["points", "selector"],
        "wait_for" => &["condition", "selector", "text", "timeout_ms", "quiet_ms"],
        "animations" => &["selector"],
        "mutations" => &["selector", "duration_ms"],
        "scroll" => &["selector", "dx", "dy"],
        "press" => &["key", "selector"],
        "touch" => &["selector", "dx", "dy"],
        "wheel" => &["selector", "dx", "dy"],
        "pinch" => &["selector", "dx", "dy"],
        "hover" => &["selector"],
        "display_preferences" => &["color_scheme", "reduced_motion"],
        "screenshot" => &["label"],
        _ => &[],
    }
}

/// The fields one `browser_read` call accepts.
const READ_ARGUMENTS: [&str; 22] = [
    "action",
    "url",
    "signed_in",
    "variant",
    "preview_session",
    "selector",
    "offset",
    "condition",
    "text",
    "timeout_ms",
    "quiet_ms",
    "duration_ms",
    "ms",
    "dx",
    "dy",
    "preset",
    "height",
    "color_scheme",
    "reduced_motion",
    "styles",
    "points",
    "label",
];
/// The fields one `browser_input` call accepts.
const INPUT_ARGUMENTS: [&str; 9] = [
    "action", "selector", "text", "key", "vault", "totp", "origin", "dx", "dy",
];
const RECORD_ARGUMENTS: [&str; 1] = ["action"];

/// The argument names browser tool `name` accepts: one call's fields, plus `steps` for
/// a `script` call of `browser_read` or `browser_input`.
#[must_use]
pub fn arguments(name: &str) -> Option<Vec<&'static str>> {
    let (call, script): (&[&str], &[&str]) = match name {
        "browser_read" => (&READ_ARGUMENTS, &["steps"]),
        "browser_input" => (&INPUT_ARGUMENTS, &["steps"]),
        "browser_record" => (&RECORD_ARGUMENTS, &[]),
        _ => return None,
    };
    Some(call.iter().chain(script).copied().collect())
}

/// Attributes that say what an element is, not what somebody typed into it.
const PLAIN_ATTRIBUTES: [&str; 32] = [
    "action",
    "alt",
    "aria-checked",
    "aria-controls",
    "aria-current",
    "aria-describedby",
    "aria-expanded",
    "aria-haspopup",
    "aria-hidden",
    "aria-label",
    "aria-labelledby",
    "aria-pressed",
    "aria-selected",
    "autocomplete",
    "class",
    "contenteditable",
    "data-cy",
    "data-qa",
    "data-state",
    "data-test",
    "data-test-id",
    "data-testid",
    "for",
    "href",
    "id",
    "method",
    "name",
    "placeholder",
    "rel",
    "role",
    "src",
    "type",
];

/// Those of them that hold words for people, which a page may make from what was typed: after that
/// only the whole of one may be compared, not its start, end or middle.
const SHOWN_ATTRIBUTES: [&str; 3] = ["alt", "aria-label", "placeholder"];

/// Whether a CSS selector tests what an attribute holds that may repeat a field's value
/// (`[value^="a"]`). Many pages copy what is typed into one, so matches would spell out a typed
/// vault entry letter by letter: one named like a value always counts, and once an entry was
/// `typed` in this browser every one not known to be plain. Presence alone (`[value]`) says
/// nothing. An escape or a comment inside the brackets before the comparison counts as hiding.
#[must_use]
pub fn compares_value(selector: &str, typed: bool) -> bool {
    let chars: Vec<char> = selector.chars().collect();
    let mut at = 0;
    while at < chars.len() {
        match chars[at] {
            '\\' => at += 2,
            '/' if chars.get(at + 1) == Some(&'*') => at = after_comment(&chars, at),
            quote @ ('"' | '\'') => at = after_string(&chars, at, quote),
            '[' => {
                let mut name = String::new();
                at += 1;
                while at < chars.len() && !matches!(chars[at], '=' | ']' | '"' | '\'') {
                    if chars[at] == '\\' || (chars[at] == '/' && chars.get(at + 1) == Some(&'*')) {
                        return true;
                    }
                    name.push(chars[at]);
                    at += 1;
                }
                if chars.get(at) != Some(&']') {
                    let part = name.ends_with(['~', '|', '^', '$', '*']);
                    let name = name.trim_end_matches(['~', '|', '^', '$', '*']).trim();
                    let name = name.rsplit('|').next().unwrap_or_default();
                    let name = name.trim().to_lowercase();
                    if name.contains("value")
                        || (typed
                            && (!PLAIN_ATTRIBUTES.contains(&name.as_str())
                                || (part && SHOWN_ATTRIBUTES.contains(&name.as_str()))))
                    {
                        return true;
                    }
                }
                while at < chars.len() && chars[at] != ']' {
                    at = match chars[at] {
                        '\\' => at + 2,
                        '/' if chars.get(at + 1) == Some(&'*') => after_comment(&chars, at),
                        quote @ ('"' | '\'') => after_string(&chars, at, quote),
                        _ => at + 1,
                    };
                }
                at += 1;
            }
            _ => at += 1,
        }
    }
    false
}

/// The place after a CSS comment that starts at `at`.
fn after_comment(chars: &[char], at: usize) -> usize {
    let mut at = at + 2;
    while at < chars.len() && !(chars[at] == '*' && chars.get(at + 1) == Some(&'/')) {
        at += 1;
    }
    at + 2
}

/// The place after a CSS string that starts at `at` with `quote`.
fn after_string(chars: &[char], at: usize, quote: char) -> usize {
    let mut at = at + 1;
    while at < chars.len() && chars[at] != quote {
        at += if chars[at] == '\\' { 2 } else { 1 };
    }
    at + 1
}

/// Rejects unknown or action-inapplicable fields before browser effects, dropping empty
/// optional fields a schema may emit. Returns the action.
///
/// # Errors
/// A rejection naming the first rule broken.
pub fn validate_args(name: &str, args: &mut Map<String, Value>) -> Result<&'static str, Fault> {
    let action = args.get("action").and_then(Value::as_str).unwrap_or("");
    let (allowed, action): (&[&str], &'static str) = match name {
        "browser_read" => {
            let Some(found) = READ_ACTIONS.iter().find(|known| **known == action) else {
                return Err(Fault::rejected(format!(
                    "browser_read actions: {}; click, type, press and touch use browser_input",
                    READ_ACTIONS.join(", ")
                )));
            };
            (&READ_ARGUMENTS, found)
        }
        "browser_input" => {
            let Some(found) = INPUT_ACTIONS.iter().find(|known| **known == action) else {
                return Err(Fault::rejected(
                    "browser_input actions: click, type, press, touch, wheel, pinch, hover, save_login; everything else uses browser_read",
                ));
            };
            (&INPUT_ARGUMENTS, found)
        }
        "browser_record" => {
            let Some(found) = ["start", "stop", "status"]
                .iter()
                .find(|known| **known == action)
            else {
                return Err(Fault::rejected("Unsupported recorder action"));
            };
            (&RECORD_ARGUMENTS, found)
        }
        _ => return Err(Fault::rejected("Unknown browser tool")),
    };
    if args.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(Fault::rejected("Unknown browser argument"));
    }
    let keys: Vec<String> = args.keys().cloned().collect();
    for key in keys {
        if key == "action" || permitted(action).contains(&key.as_str()) {
            continue;
        }
        if !blank(args.get(&key)) {
            return Err(Fault::rejected("Arguments do not apply to this action"));
        }
        args.remove(&key);
    }
    if [
        "read",
        "animations",
        "scroll",
        "press",
        "wait_for",
        "pixels",
    ]
    .contains(&action)
        && blank(args.get("selector"))
    {
        args.remove("selector");
    }
    // signed_in is Rust's to apply when it chooses the authority; the browser only checks
    // its type.
    if let Some(signed_in) = args.remove("signed_in") {
        if !signed_in.is_boolean() {
            return Err(Fault::rejected("signed_in must be true or false"));
        }
    }
    if action == "navigate" && !truthy(args.get("url")) {
        return Err(Fault::rejected("Navigate needs a url"));
    }
    if action == "preview" && !truthy(args.get("variant")) {
        return Err(Fault::rejected("Preview needs a variant"));
    }
    if let Some(selector) = args.get("selector") {
        if !selector.as_str().is_some_and(|selector| {
            (1..=256).contains(&selector.chars().count()) && !selector.contains('\0')
        }) {
            return Err(Fault::rejected("Invalid bounded CSS selector"));
        }
    }
    if let Some(text) = args.get("text") {
        if !text
            .as_str()
            .is_some_and(|text| text.len() <= 4096 && !text.contains('\0'))
        {
            return Err(Fault::rejected("Literal text exceeds limit"));
        }
        // The driver presses these as keys: a Tab would carry the rest into the next field.
        if text
            .as_str()
            .is_some_and(|text| text.contains(|c| matches!(c, '\t' | '\u{e000}'..='\u{f8ff}')))
        {
            return Err(Fault::rejected(
                "Literal text holds a key such as Tab; type each field by itself and use press for keys",
            ));
        }
    }
    if matches!(action, "click" | "type") && !truthy(args.get("selector")) {
        return Err(Fault::rejected("Action requires a selector"));
    }
    if action == "type" && args.contains_key("text") == args.contains_key("vault") {
        return Err(Fault::rejected(
            "Type needs either literal text or a vault entry name",
        ));
    }
    if let Some(vault) = args.get("vault") {
        if !vault.as_str().is_some_and(vault_name) {
            return Err(Fault::rejected("Invalid vault entry name"));
        }
    }
    if let Some(totp) = args.get("totp") {
        if !totp.is_boolean() || !args.contains_key("vault") {
            return Err(Fault::rejected(
                "totp is true or false and goes with a vault entry",
            ));
        }
    }
    if action == "save_login" && !args.get("origin").is_some_and(valid_origin) {
        return Err(Fault::rejected(
            "save_login needs the site's https origin, for example https://example.com",
        ));
    }
    if action == "screen_size"
        && !args
            .get("preset")
            .and_then(Value::as_str)
            .is_some_and(|preset| VIEWPORTS.iter().any(|(name, _, _)| *name == preset))
    {
        let names: Vec<&str> = VIEWPORTS.iter().map(|(name, _, _)| *name).collect();
        return Err(Fault::rejected(format!(
            "screen_size preset must be one of {}",
            names.join(", ")
        )));
    }
    if let Some(offset) = args.get("offset") {
        if !(is_int(offset) && int_in(offset, 0, MAX_READ_OFFSET)) {
            return Err(Fault::rejected(
                "Read offset must be a whole number of characters",
            ));
        }
    }
    if action == "measure" {
        if !truthy(args.get("selector")) {
            return Err(Fault::rejected("Measure requires a selector"));
        }
        if args
            .get("styles")
            .is_some_and(|styles| !styles.is_boolean())
        {
            return Err(Fault::rejected("styles must be true or false"));
        }
    }
    if action == "pixels" {
        let points = args.get("points");
        let none = matches!(points, None | Some(Value::Null))
            || points.and_then(Value::as_array).is_some_and(Vec::is_empty);
        if none && !truthy(args.get("selector")) {
            return Err(Fault::rejected("Pixels needs points or a selector"));
        }
        if !none && !points.is_some_and(valid_points) {
            return Err(Fault::rejected(
                "points must be up to 20 objects with whole-pixel x and y inside the viewport",
            ));
        }
    }
    if action == "wait_for" {
        let condition = args.get("condition").and_then(Value::as_str);
        if !condition.is_some_and(|condition| WAIT_CONDITIONS.contains(&condition)) {
            return Err(Fault::rejected(format!(
                "Wait condition must be one of {}",
                WAIT_CONDITIONS.join(", ")
            )));
        }
        if matches!(condition, Some("visible" | "hidden")) && !truthy(args.get("selector")) {
            return Err(Fault::rejected("This wait condition requires a selector"));
        }
        if condition == Some("text") && !truthy(args.get("text")) {
            return Err(Fault::rejected("A text wait requires the text to wait for"));
        }
        for (key, low, high) in [("timeout_ms", 100, 10000), ("quiet_ms", 100, 10000)] {
            if let Some(value) = args.get(key) {
                if !(is_int(value) && int_in(value, low, high)) {
                    return Err(Fault::rejected(format!(
                        "{key} must be a whole number from {low} to {high}"
                    )));
                }
            }
        }
    }
    if action == "delay" {
        if let Some(value) = args.get("ms") {
            if !(is_int(value) && int_in(value, 1, 10_000)) {
                return Err(Fault::rejected("ms must be a whole number from 1 to 10000"));
            }
        }
    }
    if action == "mutations" {
        if let Some(value) = args.get("duration_ms") {
            if !(is_int(value) && int_in(value, 100, 10000)) {
                return Err(Fault::rejected(
                    "duration_ms must be a whole number from 100 to 10000",
                ));
            }
        }
    }
    if action == "scroll" {
        for key in ["dx", "dy"] {
            if let Some(value) = args.get(key) {
                if !(is_int(value) && int_in(value, -MAX_SCROLL, MAX_SCROLL)) {
                    return Err(Fault::rejected(
                        "Scroll distances must be whole pixels within 20000",
                    ));
                }
            }
        }
        if !truthy(args.get("selector")) && !truthy(args.get("dx")) && !truthy(args.get("dy")) {
            return Err(Fault::rejected(
                "Scroll needs a selector to bring into view or a distance",
            ));
        }
    }
    if action == "keyboard"
        && !args
            .get("height")
            .is_some_and(|value| is_int(value) && (0..=600).contains(&value.as_i64().unwrap_or(-1)))
    {
        return Err(Fault::rejected(
            "keyboard needs height: whole pixels 0 (closed) to 600",
        ));
    }
    if matches!(action, "touch" | "wheel" | "pinch" | "hover") {
        if blank(args.get("selector")) {
            return Err(Fault::rejected(format!("{action} needs a selector")));
        }
        if action != "hover" {
            for key in ["dx", "dy"] {
                if let Some(value) = args.get(key) {
                    if !is_int(value) || value.as_i64().is_none_or(|v| v.abs() > 2000) {
                        return Err(Fault::rejected(
                            "Touch, wheel and pinch distances must be whole pixels within 2000",
                        ));
                    }
                }
            }
        }
    }
    if action == "wheel" && !truthy(args.get("dx")) && !truthy(args.get("dy")) {
        return Err(Fault::rejected("wheel needs a distance: dx or dy"));
    }
    if action == "pinch" && !truthy(args.get("dx")) && !truthy(args.get("dy")) {
        return Err(Fault::rejected(
            "pinch needs a distance: dx or dy, how far each finger travels",
        ));
    }
    if action == "press"
        && !args
            .get("key")
            .and_then(Value::as_str)
            .is_some_and(|key| KEYS.iter().any(|(name, _)| *name == key))
    {
        let names: Vec<&str> = KEYS.iter().map(|(name, _)| *name).collect();
        return Err(Fault::rejected(format!(
            "Key must be one of {}",
            names.join(", ")
        )));
    }
    if action == "display_preferences" {
        if !args.contains_key("color_scheme") && !args.contains_key("reduced_motion") {
            return Err(Fault::rejected(
                "display_preferences needs color_scheme or reduced_motion",
            ));
        }
        let known = |key: &str, table: &[(&str, &str)]| {
            args.get(key).is_none_or(|value| {
                value
                    .as_str()
                    .is_some_and(|value| table.iter().any(|(name, _)| *name == value))
            })
        };
        if !known("color_scheme", &COLOR_SCHEMES) {
            return Err(Fault::rejected(
                "color_scheme must be light, dark or default",
            ));
        }
        if !known("reduced_motion", &REDUCED_MOTION) {
            return Err(Fault::rejected("reduced_motion must be reduce or default"));
        }
    }
    Ok(action)
}

fn valid_points(points: &Value) -> bool {
    points.as_array().is_some_and(|points| {
        points.len() <= MAX_PIXELS
            && points.iter().all(|point| {
                point.as_object().is_some_and(|point| {
                    point.len() == 2
                        && point
                            .get("x")
                            .is_some_and(|x| is_int(x) && int_in(x, 0, 1599))
                        && point
                            .get("y")
                            .is_some_and(|y| is_int(y) && int_in(y, 0, 1199))
                })
            })
    })
}

#[cfg(test)]
mod preview_route_tests {
    use super::{validate_path, Pages};
    use serde_json::{json, Value};

    /// Every app tab, as a test of routes rather than of page rules.
    fn any_tab() -> Pages {
        Pages::from_authority(&json!({"landing_tab":"wiki","app_pages":[{"tab":"*"}]}))
            .expect("rules")
    }

    #[test]
    fn a_test_persona_browser_opens_its_own_account_routes_and_others_stay_confined() {
        let sid = "12345678-1234-4123-8123-123456789abc";
        let other = "87654321-4321-4321-8321-cba987654321";
        let persona = Pages::from_authority(&Pages::test_persona().authority()).expect("rules");
        assert!(persona.persona);
        let route = format!("/app?tab=chat&session_id={other}");
        assert_eq!(
            validate_path(&Value::from(route.clone()), sid, "shared_default", &persona).unwrap(),
            route
        );
        assert!(validate_path(&Value::from(route), sid, "shared_default", &any_tab()).is_err());
        for path in [
            "/api/v3/sessions",
            "/api/v3/user/status",
            "/api/v3/accounts",
        ] {
            assert_eq!(
                validate_path(&Value::from(path), sid, "shared_default", &persona).unwrap(),
                path
            );
            assert!(validate_path(&Value::from(path), sid, "shared_default", &any_tab()).is_err());
        }
        // Still only exact relative routes on this origin, and no API query strings.
        for bad in [
            "https://other.test/app",
            "/app/../x",
            "/api/v3/sessions?x=1",
            "/web//a",
        ] {
            assert!(validate_path(&Value::from(bad), sid, "shared_default", &persona).is_err());
        }
        // The flag comes only from the trusted authority, exactly true.
        for authority in [
            json!({"landing_tab":"app","app_pages":[{"tab":"*"}],"persona":false}),
            json!({"landing_tab":"app","app_pages":[{"tab":"*"}],"persona":"yes"}),
            json!({"landing_tab":"app","app_pages":[{"tab":"*"}],"persona":true,"x":1}),
        ] {
            assert!(Pages::from_authority(&authority).is_none(), "{authority}");
        }
        assert!(!any_tab().persona);
    }

    #[test]
    fn a_draft_check_opens_the_apps_pages_but_not_keys_or_other_conversations() {
        let sid = "12345678-1234-4123-8123-123456789abc";
        let other = "87654321-4321-4321-8321-cba987654321";
        let draft = Pages::from_authority(&Pages::draft_check().authority()).expect("rules");
        let check =
            |path: &str| validate_path(&Value::from(path), sid, "shared_default", &draft).is_ok();
        // The chat beside the page is its own, never the person's latest one.
        for (path, shown) in [
            ("/app?tab=builds", "/app?tab=builds&session_id="),
            (
                "/agent/helper/abilities",
                "/agent/helper/abilities?session_id=",
            ),
        ] {
            let opened = validate_path(&Value::from(path), sid, "shared_default", &draft);
            assert_eq!(opened.ok(), Some(format!("{shown}{sid}")));
        }
        for open in [
            "/app?tab=builds",
            "/app?tab=app&appView=issues",
            "/app?tab=session-metrics",
            "/agent/helper/abilities",
            "/agent/helper",
        ] {
            assert!(check(open), "{open}");
        }
        assert!(check(&format!("/agent/helper/chat/{sid}")));
        assert!(check(&format!("/app?tab=chat&session_id={sid}")));
        for closed in [
            "/app?tab=account".to_owned(),
            "/app?tab=profile".into(),
            "/app?tab=host-admin".into(),
            "/app?tab=app&appView=files".into(),
            "/agent/helper/connections".into(),
            "/agent/helper/permissions-actions".into(),
            format!("/agent/helper/chat/{other}"),
            format!("/app?tab=chat&session_id={other}"),
            "/api/v3/admin/builds".into(),
            "/web/shell/shell.js".into(),
        ] {
            assert!(!check(&closed), "{closed}");
        }
        let shown = |hash: &str| super::hash_allowed(hash, &[], &draft);
        assert!(shown("/admin/builds") && shown("/agents/one/abilities") && shown(""));
        assert!(!shown("/account") && !shown("/agents/one/permissions-actions"));
    }

    #[test]
    fn source_asset_route_points_to_file_read() {
        let sid = "083cd9bb-7c27-4022-a9de-09e7110a9e92";
        let fault = validate_path(
            &Value::from("/web/chat/elements/activity-group/style.css"),
            sid,
            "shared_default",
            &any_tab(),
        )
        .unwrap_err();
        assert!(format!("{fault:?}").contains("file_read"));
        let api = validate_path(
            &Value::from("/api/v3/other"),
            sid,
            "shared_default",
            &any_tab(),
        )
        .unwrap_err();
        assert!(format!("{api:?}").contains("Unsupported current-session read route"));
    }

    #[test]
    fn the_app_route_opens_only_its_own_session_on_the_landing_tab() {
        let sid = "083cd9bb-7c27-4022-a9de-09e7110a9e92";
        let other = "21e5ab5f-89d9-46ee-a417-96b1de77c1a8";
        let path = |p: String| validate_path(&Value::from(p), sid, "shared_default", &any_tab());
        assert!(path(format!("/app?session_id={sid}")).is_ok());
        assert!(path(format!("/app?session_id={other}")).is_err());
        assert!(path("/app?session_id=not-a-session".into()).is_err());
        assert_eq!(
            path("/".into()).unwrap(),
            format!("/app?tab=wiki&session_id={sid}")
        );
        let shipped = validate_path(
            &Value::from("/app?tab=agents&agent=shared_default&agentView=abilities"),
            sid,
            "shared_default",
            &Pages::default(),
        )
        .unwrap_err();
        assert!(
            format!("{shipped:?}").contains(super::PAGE_BLOCKED),
            "{shipped:?}"
        );
        assert!(format!("{shipped:?}").contains("agentView=abilities"));
    }

    #[test]
    fn an_agent_address_opens_only_the_browsers_own_conversation() {
        let sid = "083cd9bb-7c27-4022-a9de-09e7110a9e92";
        let other = "21e5ab5f-89d9-46ee-a417-96b1de77c1a8";
        let check = |path: &str, pages: &Pages| {
            validate_path(&Value::from(path), sid, "shared_default", pages).is_ok()
        };
        let chat = Pages::from_authority(
            &json!({"landing_tab":"wiki","app_pages":[{"tab":"wiki"},{"tab":"chat"}]}),
        )
        .expect("rules");
        let own = format!("/agent/helper/chat/{sid}");
        assert!(check(&own, &chat));
        assert!(check(&format!("{own}?main=%2Fwiki"), &chat));
        let persona = Pages::from_authority(&Pages::test_persona().authority()).expect("rules");
        for closed in [
            format!("/agent/helper/chat/{other}"),
            "/agent/helper".into(),
            "/agent/helper/abilities".into(),
        ] {
            assert!(!check(&closed, &any_tab()), "{closed}");
            assert!(check(&closed, &persona), "{closed}");
        }
        for never in [
            "/agent/helper/mcp",
            "/agent/helper/a2a",
            "/agent/",
            "/agent/helper/chat/x/y",
            "/agent/helper?embed_auth=x",
        ] {
            assert!(!check(never, &persona), "{never}");
        }
    }

    /// A URL for another session names both ids, so the caller can fix it in one step.
    #[test]
    fn a_foreign_session_route_names_the_mismatch() {
        let sid = "083cd9bb-7c27-4022-a9de-09e7110a9e92";
        let other = "94eca013-8f08-49ef-8a95-d44274439666";
        let fault = validate_path(
            &Value::from(format!("/api/v3/sessions/{other}/messages")),
            sid,
            "shared_default",
            &any_tab(),
        )
        .unwrap_err();
        let text = format!("{fault:?}");
        assert!(text.contains(other), "{text}");
        assert!(text.contains(sid), "{text}");
    }

    #[test]
    fn hash_route_must_be_the_named_page_or_chat() {
        let pages = |list: Value| {
            Pages::from_authority(&json!({"landing_tab":"session-metrics","app_pages":list}))
                .unwrap()
        };
        let metrics = pages(json!([{"tab":"session-metrics"}]));
        let with_chat = pages(json!([{"tab":"session-metrics"},{"tab":"chat"}]));
        let query = |tab: &str| vec![("tab".to_owned(), tab.to_owned())];
        assert!(super::hash_allowed("", &query("session-metrics"), &metrics));
        assert!(super::hash_allowed(
            "/session-metrics",
            &query("session-metrics"),
            &metrics
        ));
        assert!(super::hash_allowed("/session-metrics", &[], &metrics));
        assert!(!super::hash_allowed(
            "/admin/builds",
            &query("session-metrics"),
            &metrics
        ));
        assert!(!super::hash_allowed(
            "/admin/host-admin",
            &query("session-metrics"),
            &metrics
        ));
        assert!(!super::hash_allowed(
            "/sessions",
            &query("session-metrics"),
            &metrics
        ));
        assert!(!super::hash_allowed(
            "/chat",
            &query("session-metrics"),
            &metrics
        ));
        assert!(super::hash_allowed("/chat", &query("chat"), &with_chat));
        assert!(!super::hash_allowed(
            "/sessions",
            &query("chat"),
            &with_chat
        ));
        assert!(super::hash_allowed(
            "/admin/builds",
            &[],
            &Pages::test_persona()
        ));
    }
}
