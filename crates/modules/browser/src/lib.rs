//! Browsers the agent drives through Browser Control: a private server browser, or the person's
//! own Chrome or Firefox through the app's browser extension.
//!
//! The extension links to one account and long-polls for queued actions; a Browser Control
//! call decided for the own browser queues one action and waits for its result. This crate
//! holds the pure rules: which sites an agent may control, action admission, link codes
//! and the queued call's lifecycle. Browser Control runs in the worker's browser package;
//! this crate holds its site-policy parsing. The root adapter (`host/browser.rs`) owns
//! storage, routes, authority and tool dispatch.
pub mod grants;
pub mod limits;
pub mod own;
pub mod page;
pub mod pages;
pub mod picture;
pub mod queue;
pub mod sign_ins;
pub mod split;
pub mod visitors;

use anyhow::{bail, Result};
use serde_json::{json, Value};

/// Tools served by this module: Browser Control's.
pub const TOOLS: &[&str] = &[
    "browser_read",
    "browser_input",
    "browser_test",
    "browser_sign_in",
    "browser_record",
    "browser_status",
    "request_site",
    "save_site",
];
/// Browser Control's tools, run in the worker's private browser.
/// (`request_site` only opens a chat panel and `save_site` only edits the agent's settings, so
/// neither reaches the worker.)
pub const SERVER_TOOLS: &[&str] = &[
    "browser_read",
    "browser_input",
    "browser_test",
    "browser_sign_in",
    "browser_record",
];
/// The ability whose per-agent settings hold Browser Control's allow and block lists.
pub const SERVER_ABILITY: &str = "browser_control";
/// Most hosts in one Browser Control site list.
pub const SERVER_SITES_MAX: usize = 600;
/// The chat panel `request_site` opens for an agent editor to allow a site.
pub const SITE_PANEL: &str = "site_allow";
/// Most hosts one conversation may hold through Allow once.
pub const ONCE_SITES_MAX: usize = 20;

/// Where a host stands against Browser Control's allow and block lists.
#[derive(Debug, PartialEq, Eq)]
pub enum SiteStanding {
    /// Blocked by the agent's block list; only the owner can change that.
    Blocked,
    /// Already reachable: listed or covered by a listed parent.
    Allowed,
    /// Not on the allow list (an empty list allows nothing): an editor may add it.
    Missing,
}

/// The allow list entry that stands for every public website: put there by the server for an agent
/// whose [`UNRESTRICTED_SETTING`] is on, never read from a site list ([`sites`] drops it).
pub const ANY_SITE: &str = "*";
/// Browser Control's setting that opens every public website; off unless set to true.
pub const UNRESTRICTED_SETTING: &str = "unrestricted";

/// Whether Browser Control's `settings` let the agent open any public website. Never for a
/// visitor (`guest`): they get only the listed sites, in every browser.
#[must_use]
pub fn unrestricted(settings: &Value, guest: bool) -> bool {
    !guest && settings[UNRESTRICTED_SETTING] == true
}

/// Whether an allow list holds [`ANY_SITE`].
#[must_use]
pub fn any_site(allow: &[String]) -> bool {
    allow.iter().any(|entry| entry == ANY_SITE)
}

/// The allow list without [`ANY_SITE`]: the sites listed by name.
#[must_use]
pub fn named_sites(allow: &[String]) -> Vec<String> {
    allow
        .iter()
        .filter(|entry| *entry != ANY_SITE)
        .cloned()
        .collect()
}

/// Whether `host` is `entry` or one of its subdomains; a dot at its end names the same website.
fn covered(host: &str, entry: &str) -> bool {
    let host = host.trim_end_matches('.');
    host == entry || host.ends_with(&format!(".{entry}"))
}

/// Where `host` stands: the block list wins, and only listed hosts are allowed; an empty
/// allow list allows nothing. [`ANY_SITE`] allows every host, so a caller that must keep the
/// app's own or a private address closed checks [`forbidden_host`] as well.
pub fn site_standing(host: &str, allow: &[String], block: &[String]) -> SiteStanding {
    if block.iter().any(|entry| covered(host, entry)) {
        SiteStanding::Blocked
    } else if any_site(allow) || allow.iter().any(|entry| covered(host, entry)) {
        SiteStanding::Allowed
    } else {
        SiteStanding::Missing
    }
}
/// Browser Control's setting for signing in to this app on navigation; on unless set to false.
pub const SIGN_IN_SETTING: &str = "sign_in_app";
/// How long a signed-in browser session lasts. Each call still gets at most a ten-minute lease.
pub const SIGN_IN_SECS: u64 = 1800;
/// A signed-in session this close to its end is replaced by a new one on the next call.
pub const RENEW_SECS: u64 = 120;
/// Saved site sign-ins, in the user's own store, one per site under its origin's digest.
pub const SITE_PREFIX: &str = "administrator_browser:site:";
/// The most one saved sign-in keeps, serialized: its cookies, steps and dates.
pub const SITE_MAX_BYTES: usize = 256 * 1024;

/// A queued action nobody fetches within this window fails as not started.
pub const OFFLINE_SECS: u64 = 30;
/// A device that polled within this window is online.
pub const RECENT_SECS: u64 = 60;
/// A fetched action is offered this long; unacknowledged, it returns to the queue.
pub const LEASE_SECS: u64 = 30;
/// An acknowledged action waits this long for its result before it is uncertain.
pub const ANSWER_SECS: u64 = 120;
/// Extension long-poll window.
pub const POLL_SECS: u64 = 25;
/// A link code is valid for this long, once.
pub const LINK_SECS: u64 = 120;

/// The longest allowlist setting accepted, in characters.
pub const SITES_MAX_CHARS: usize = 2000;

/// Hosts from the agent's `sites` setting: separated by commas, semicolons, spaces or new lines, with
/// any pasted scheme, path or port dropped. `*.` prefixes are accepted and mean the same
/// as the bare host, which already covers its subdomains. Each has the form it has in a page's
/// address, so a name in other letters is its `xn--` one.
pub fn sites(setting: &str) -> Vec<String> {
    setting
        .split(|c: char| matches!(c, ',' | ';' | '\u{ff0c}' | '\u{3001}') || c.is_whitespace())
        .filter_map(|entry| {
            let entry = entry.trim().to_ascii_lowercase();
            let entry = entry
                .split_once("://")
                .map_or(entry.as_str(), |(_, rest)| rest);
            let host = entry.split(['/', ':', '?', '#']).next().unwrap_or("");
            let host = host.trim_start_matches("*.").trim_matches('.');
            if host.is_empty() {
                return None;
            }
            // First its form in an address, which can have dots the typed one writes otherwise.
            let host = url::Url::parse(&format!("http://{host}/"))
                .ok()
                .and_then(|address| address.host_str().map(str::to_owned))
                .unwrap_or_else(|| host.to_owned());
            let host = host.trim_start_matches("*.").trim_matches('.');
            (host.contains('.') || host == "localhost").then(|| host.to_owned())
        })
        .collect()
}

/// Hosts from a Browser Control `allow_sites` or `block_sites` setting, limited to the
/// characters and count the browser package accepts; anything else is dropped.
pub fn server_sites(setting: &str) -> Vec<String> {
    sites(setting)
        .into_iter()
        .filter(|host| {
            host.len() <= 253
                && host
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-_".contains(&b))
        })
        .take(SERVER_SITES_MAX)
        .collect()
}

/// Whether a Browser Control call opens this app signed in: a `navigate` to a URL on the app's
/// own `origin`, unless the agent passed `signed_in: false` or the `setting` is off.
pub fn signs_in(args: &Value, origin: &str, setting: &Value) -> bool {
    args["action"] == "navigate"
        && args["signed_in"] != false
        && *setting != false
        && args["url"]
            .as_str()
            .is_some_and(|url| url == origin || url.starts_with(&format!("{origin}/")))
}

/// The refusal for [`opens_handover`].
pub const HANDOVER_REFUSED: &str =
    "A handover link is for the person alone: give it to them, no tool opens it";

/// Whether `address` (whole, or a route of the app) is a link that hands a request over to the
/// person at `origin`, this app's own address. Such a link may give access by itself and works
/// once, so no tool of an agent fetches or opens it.
#[must_use]
pub fn opens_handover(address: &str, origin: &str) -> bool {
    let Ok(app) = url::Url::parse(origin) else {
        return false;
    };
    let Ok(target) = app.join(address.trim()) else {
        return false;
    };
    let host = |url: &url::Url| {
        let host = url.host_str().unwrap_or_default();
        host.trim_end_matches('.').to_owned()
    };
    if host(&app) != host(&target) {
        return false;
    }
    let mut parts = target
        .path_segments()
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .map(|part| {
            // Read like a form name, which undoes the percent signs.
            url::form_urlencoded::parse(part.as_bytes())
                .next()
                .map_or(String::new(), |(name, _)| name.to_lowercase())
        });
    match parts.next().as_deref() {
        Some("handover") => true,
        Some("api") => parts.nth(1).as_deref() == Some("handover"),
        _ => false,
    }
}

/// The https origin a saved site sign-in or a vault entry belongs to (`https://host` plus any
/// non-default port, as the vault stores origins); `None` for any other address.
pub fn site_origin(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    (parsed.scheme() == "https"
        && parsed.host_str().is_some()
        && parsed.username().is_empty()
        && parsed.password().is_none())
    .then(|| parsed.origin().ascii_serialization())
}

/// The vault entries a saved sign-in's steps type, in order, each once.
pub fn step_vaults(steps: &Value) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in steps
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|step| step["vault"].as_str())
    {
        if !names.iter().any(|seen| seen == name) {
            names.push(name.to_owned());
        }
    }
    names
}

/// Name suffixes that only resolve inside a private network: multicast DNS, common
/// intranet names and Tailscale's MagicDNS.
const PRIVATE_SUFFIXES: &[&str] = &[
    "localhost",
    "local",
    "localdomain",
    "internal",
    "intranet",
    "lan",
    "home.arpa",
    "ts.net",
    "tailscale.net",
];

/// Hosts the browser extension never acts on, listed or not: the app's own host, taken from
/// its public `origin`. The queued call carries them to the extension, which checks them too.
pub fn blocked_hosts(origin: &str) -> Vec<String> {
    url::Url::parse(origin)
        .ok()
        .and_then(|parsed| parsed.host_str().map(str::to_ascii_lowercase))
        .into_iter()
        .collect()
}

/// Why the extension may never act on `host`, or `None` when only the site list decides:
/// the app's own host (also through a listed parent or subdomain of it), loopback, IP
/// literals of any kind, and private-network or Tailscale names (BROWSER-5).
pub fn forbidden_host(host: &str, blocked: &[String]) -> Option<&'static str> {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let related = |a: &str, b: &str| a == b || a.ends_with(&format!(".{b}"));
    if blocked
        .iter()
        .any(|app| related(&host, app) || related(app, &host))
    {
        return Some("this app's own address");
    }
    let last = host.rsplit('.').next().unwrap_or("");
    let ip = matches!(
        url::Url::parse(&format!("http://{host}/"))
            .ok()
            .and_then(|u| u.host().map(|h| h.to_owned())),
        Some(url::Host::Ipv4(_) | url::Host::Ipv6(_))
    );
    // A name whose last label is a number is an address in a browser's eyes (`0x7f.1`).
    if ip || host.contains([':', '[']) || last.starts_with(|c: char| c.is_ascii_digit()) {
        return Some("an IP address");
    }
    if PRIVATE_SUFFIXES.iter().any(|suffix| related(&host, suffix)) {
        return Some("a private-network address");
    }
    None
}

/// A site list setting (Browser Control's `allow_sites`), split into the hosts
/// it may use and the entries it refuses whatever the setting says ([`forbidden_host`]).
pub fn extension_sites(setting: &str, blocked: &[String]) -> (Vec<String>, Vec<String>) {
    sites(setting)
        .into_iter()
        .partition(|host| forbidden_host(host, blocked).is_none())
}

/// The own browser's sites for an agent's Browser Control settings (`allow_sites`,
/// `block_sites`): the allowed hosts it may use, the allowed entries it refuses whatever the
/// setting says ([`forbidden_host`]: the app's own address, private hosts), and the blocked
/// hosts. Only the saved settings count: sites a person allowed for one conversation through
/// `request_site` widen the server browser only. `any` ([`unrestricted`]) puts [`ANY_SITE`] first.
pub fn own_sites(settings: &Value, blocked: &[String], any: bool) -> OwnSites {
    let text = |key: &str| settings[key].as_str().unwrap_or("");
    let (mut allow, refused) = extension_sites(text("allow_sites"), blocked);
    if any {
        allow.insert(0, ANY_SITE.to_owned());
    }
    OwnSites {
        allow,
        refused,
        block: sites(text("block_sites")),
    }
}

/// [`own_sites`]: what the own browser may open, what it refuses from the allow list, and
/// the agent's blocked hosts.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct OwnSites {
    pub allow: Vec<String>,
    pub refused: Vec<String>,
    pub block: Vec<String>,
}

impl OwnSites {
    /// Why `url` may not be opened in the own browser, or `None`: the block list wins over the
    /// allow list, and an empty allow list opens nothing. `parents_open` says the person has a
    /// browser online that reads `blocked_sites` ([`BLOCKED_SITES_MIN`]), so a parent of a
    /// blocked host is not closed here (an older browser that takes the call still refuses it).
    pub fn refusal(&self, url: &str, parents_open: bool) -> Option<String> {
        let host = url::Url::parse(url)
            .ok()
            .and_then(|parsed| parsed.host_str().map(str::to_ascii_lowercase))?;
        match site_standing(&host, &self.allow, &self.block) {
            SiteStanding::Blocked => Some(format!(
                "{url} is on this agent's blocked sites; only the agent's owner can change that in Browser Control's settings"
            )),
            // An extension older than 0.14.0 matches its never-list both ways (`never`), so a parent of a blocked
            // host is closed there too: say why before it answers with a reason meant for the
            // app's own or private addresses.
            _ if parents_open => None,
            _ => self
                .block
                .iter()
                .find(|entry| entry.ends_with(&format!(".{host}")))
                .map(|entry| format!(
                    "{url} is closed in the person's own browser because this agent blocks {entry}, and the person's browser extension is older than 0.14.0, so it cannot tell a site apart from its blocked subdomains; updating the extension opens it, or the agent's owner can change the blocked sites in Browser Control's settings"
                )),
        }
    }

    /// The hosts the extension must never act on for this call: the app's own and, until the
    /// person's extension checks a separate block list, the agent's blocked hosts too. The
    /// extension matches these both ways (a parent of a listed host as well), so blocking
    /// `admin.example.com` there also closes `example.com`: too much rather than too little.
    pub fn never(&self, app_hosts: &[String]) -> Vec<String> {
        let mut hosts = app_hosts.to_vec();
        hosts.extend(self.block.iter().cloned());
        hosts.dedup();
        hosts
    }

    /// What `browser_status` tells the agent about the own browser's sites: the hosts it may
    /// open, the listed hosts it refuses with each reason ([`forbidden_host`] against
    /// `app_hosts`), the blocked hosts, and the allowed hosts a blocked subdomain closes while
    /// no browser of the person's reads `blocked_sites` (`parents_open` false, [`OwnSites::refusal`]).
    pub fn view(&self, app_hosts: &[String], parents_open: bool) -> Value {
        let refused: Vec<Value> = self
            .refused
            .iter()
            .map(|host| {
                let why =
                    forbidden_host(host, app_hosts).unwrap_or("never opened in the own browser");
                json!({"site": host, "reason": why})
            })
            .collect();
        let closed: Vec<Value> = self
            .allow
            .iter()
            .filter(|_| !parents_open)
            .filter_map(|host| {
                let entry = self.block.iter().find(|entry| entry.ends_with(&format!(".{host}")))?;
                Some(json!({"site": host, "reason": format!("closed because this agent blocks {entry} and the person's browser extension is older than 0.14.0, which cannot tell a site apart from its blocked subdomains; updating it opens this site")}))
            })
            .collect();
        let mut view = json!({"allowed": named_sites(&self.allow), "refused": refused, "blocked": self.block, "closed": closed});
        if any_site(&self.allow) {
            view["unrestricted"] = json!(true);
            view["rule"] = json!("Any public website may be opened, except the blocked ones, this app's own address and private addresses; allowed only names sites saved earlier.");
        }
        view
    }
}

/// Whether `url` is an http(s) address on one of `sites` or their subdomains.
pub fn site_allowed(url: &str, sites: &[String]) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };
    any_site(sites) || sites.iter().any(|site| covered(&host, site))
}

/// Whether `url` opens only through [`ANY_SITE`], not through a site listed by name: an extension
/// older than [`ANY_SITE_MIN`] would refuse it.
pub fn only_any_site(url: &str, sites: &[String]) -> bool {
    any_site(sites) && !site_allowed(url, &named_sites(sites))
}

/// Admit one own-browser extension action: required fields per action and, for actions that
/// load a page, an allowlisted address that is not `blocked` or private. The extension checks
/// the tab's current site again at every action, since a page can redirect anywhere.
pub fn check_action(args: &Value, sites: &[String], blocked: &[String]) -> Result<()> {
    let action = args["action"].as_str().unwrap_or("");
    let has = |field: &str| !args[field].is_null();
    match action {
        "open" | "navigate" => {
            let url = args["url"].as_str().unwrap_or("");
            let host = url::Url::parse(url)
                .ok()
                .and_then(|parsed| parsed.host_str().map(str::to_owned));
            if let Some(reason) = host.as_deref().and_then(|h| forbidden_host(h, blocked)) {
                bail!("{url} is {reason}; the agent's browser never acts there");
            }
            if !site_allowed(url, sites) {
                bail!("{url} is not on this agent's allowed sites; the agent's owner adds sites in the agent's browser settings");
            }
        }
        "click" if !has("ref") => bail!("click needs ref from your last read"),
        "type" if !has("ref") || !args["text"].is_string() => {
            bail!("type needs ref from your last read and text")
        }
        "press" if !args["key"].is_string() => bail!("press needs key"),
        "read" | "click" | "type" | "press" | "scroll" | "tabs" | "close" => {}
        _ => bail!("Unknown browser action {action}"),
    }
    Ok(())
}

/// The oldest extension that takes another owner's agent's calls: it sends a run id and keeps
/// those tabs apart from the person's own agents (0.7.2).
pub const CONFINED_MIN: (u32, u32, u32) = (0, 7, 2);

/// The oldest extension that reads `blocked_sites` (a host and its subdomains, never a parent)
/// and gives blocked sites their own reason (0.14.0).
pub const BLOCKED_SITES_MIN: (u32, u32, u32) = (0, 14, 0);

/// The oldest extension that reads [`ANY_SITE`] in a call's `sites` (0.16.0).
pub const ANY_SITE_MIN: (u32, u32, u32) = (0, 16, 0);

/// The never-list one queued call sends to the browser that polls for it, by that browser's
/// `version`: an extension that reads `blocked_sites` gets only the app's hosts (`app_hosts`)
/// in `blocked_hosts`, so a parent of a blocked site opens; an older one, one with no version,
/// or a call queued before `app_hosts` was stored gets the merged list (`blocked_hosts`), which
/// blocks too much rather than too little. `None` when the call stores neither.
pub fn offered_blocked_hosts(call: &Value, version: Option<&str>) -> Option<Value> {
    let list = |key: &str| match &call[key] {
        Value::Array(hosts) if !hosts.is_empty() => Some(Value::Array(hosts.clone())),
        _ => None,
    };
    if extension_supported(version, BLOCKED_SITES_MIN) {
        if let Some(Value::Array(mut app)) = list("app_hosts") {
            // An entry the extension skips in `blocked_sites` (not a plain host) stays here,
            // so it is closed as before.
            for entry in call["blocked_sites"].as_array().into_iter().flatten() {
                if let Some(host) = entry.as_str().filter(|h| !plain_host(h)) {
                    app.push(json!(host));
                }
            }
            return Some(Value::Array(app));
        }
    }
    list("blocked_hosts")
}

/// Whether the extension reads `host` from `blocked_sites` (guard.js `blockedSites`, 0.14.0):
/// trimmed, lowercased and with one trailing dot removed, it must be at least two non-empty
/// labels of a-z, 0-9 and '-'. Anything else it skips.
fn plain_host(host: &str) -> bool {
    let host = host.trim().to_ascii_lowercase();
    let host = host.strip_suffix('.').unwrap_or(&host);
    let labels: Vec<&str> = host.split('.').collect();
    labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

/// Whether a pending call may be offered to this browser run: a pinned call only to the run
/// that opened its tab, and another owner's agent's call (`confined`) only to an extension
/// that sends a run id and is at least [`CONFINED_MIN`], which keeps its tabs apart from the
/// person's own agents. A Browser Control call (`shared`) goes only to an extension at least
/// [`own::SHARED_MIN`], whose action messages it relies on, also after `forget` requeues it, and
/// one for an agent that may open any site (`any_site`) only to one at least [`ANY_SITE_MIN`];
/// one made during a draft check (`draft`) only to one at least [`own::DRAFT_MIN`].
pub fn offered_to(call: &Value, device: &str, boot: Option<&str>, version: Option<&str>) -> bool {
    pin_admits(&call["pin"], device, boot)
        && (call["confined"] != true
            || (boot.is_some() && extension_supported(version, CONFINED_MIN)))
        && (call["shared"] != true || extension_supported(version, own::SHARED_MIN))
        && (call["any_site"] != true || extension_supported(version, ANY_SITE_MIN))
        && (call["draft"].is_null() || extension_supported(version, own::DRAFT_MIN))
}

/// Refusal of `tabs` and `close` on another owner's agent.
pub const OTHER_OWNER_TABS: &str = "Listing and closing the browser's agent tabs works only on the person's own agents and the app's; open a site's page with another action instead";

/// One own-browser action on another owner's agent (PERSONAL-REACH). The extension's
/// agent tabs are shared by all the person's agents; it tells apart only tabs opened by
/// `confined` calls (0.7.2), not which agent opened one, so a page action here reaches only a
/// tab this chat's own `open` returned or that the extension adopted for it from that chat's own
/// action (`adopted_tabs`). `opened`
/// holds those, newest last, as `{tab, device, boot}`, already narrowed to the browser runs
/// still live (a browser restart numbers tabs again). Gives the arguments to send, with `tab`
/// filled in, and the `{device, boot}` the call is pinned to (none for `open`), or the refusal.
pub fn confine_to_opened(
    args: &Value,
    opened: &[Value],
) -> std::result::Result<(Value, Option<Value>), &'static str> {
    match args["action"].as_str().unwrap_or("") {
        "open" => Ok((args.clone(), None)),
        "tabs" | "close" => Err(OTHER_OWNER_TABS),
        _ => {
            let entry = match args["tab"].as_i64() {
                Some(tab) => opened
                    .iter()
                    .rev()
                    .find(|o| o["tab"].as_i64() == Some(tab))
                    .ok_or("That tab was not opened in this chat; use open first")?,
                None => opened
                    .last()
                    .ok_or("No tab is open in this chat yet; use open first")?,
            };
            let mut args = args.clone();
            args["tab"] = entry["tab"].clone();
            Ok((
                args,
                Some(json!({"device":entry["device"],"boot":entry["boot"]})),
            ))
        }
    }
}

/// Whether a device whose poll sent `device` and `boot` may take a call pinned to `pin`.
pub fn pin_admits(pin: &Value, device: &str, boot: Option<&str>) -> bool {
    pin.is_null()
        || (pin["device"].as_str() == Some(device)
            && boot.is_some_and(|boot| pin["boot"].as_str() == Some(boot)))
}

/// Whether a call pinned to `pin` is for an earlier run of the browser `device`, which now polls as
/// `boot`: its tab is gone, and no other browser may take the call.
pub fn pin_lapsed(pin: &Value, device: &str, boot: Option<&str>) -> bool {
    pin["device"].as_str() == Some(device) && boot.is_some() && !pin_admits(pin, device, boot)
}

/// The extension's `major.minor.patch` version, as it sends it with every poll.
pub fn extension_version(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.trim().split('.').map(|part| {
        (!part.is_empty() && part.len() <= 6 && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse::<u32>().ok())
            .flatten()
    });
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// Whether an extension that sent `sent` may take actions: at least `minimum`. A missing or
/// unreadable version (every install older than 0.3.0 sends none) is refused.
pub fn extension_supported(sent: Option<&str>, minimum: (u32, u32, u32)) -> bool {
    sent.and_then(extension_version)
        .is_some_and(|version| version >= minimum)
}

/// The site a member's consent to `url` is given for: the entry of `sites` that covers its host
/// or, where only [`ANY_SITE`] does, the host itself, so nobody ever agrees to "every site".
pub fn site_entry(url: &str, sites: &[String]) -> Option<String> {
    let host = url::Url::parse(url)
        .ok()?
        .host_str()?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let named = sites
        .iter()
        .find(|site| *site != ANY_SITE && covered(&host, site));
    named.cloned().or_else(|| any_site(sites).then_some(host))
}

/// The member-consent check for one own-browser action (D3), given the entries of
/// `sites` the user agreed to for this agent: `Err(entry)` names the site an open or
/// navigate needs consent for ([`site_entry`]); `Err("")` refuses any other page action while the
/// user has agreed to no site at all. `tabs` and `close` never need consent. The extension checks
/// the tab's site against the same `consented` entries at every action.
pub fn consent_refusal(args: &Value, sites: &[String], consented: &[String]) -> Result<(), String> {
    let agreed = |entry: &str| {
        consented
            .iter()
            .any(|site| site == entry || (any_site(sites) && covered(entry, site)))
    };
    match args["action"].as_str().unwrap_or("") {
        "tabs" | "close" => Ok(()),
        "open" | "navigate" => match site_entry(args["url"].as_str().unwrap_or(""), sites) {
            Some(entry) if !agreed(&entry) => Err(entry),
            _ => Ok(()),
        },
        _ if consented.is_empty() => Err(String::new()),
        _ => Ok(()),
    }
}

/// A queued call no device holds: never fetched, or offered and left unacknowledged.
pub fn open(call: &Value, at: u64) -> bool {
    match call["state"].as_str() {
        Some("pending") => true,
        Some("offered") => at > since(call, "offered") + LEASE_SECS,
        _ => false,
    }
}

/// The tabs an extension result says became the agent's: `new_tabs` entries with
/// `"adopted": true` and a tab id (extension 0.9.0). An entry the person kept
/// (`"adopted": false`, Firefox popups included, which have no tab) is never one of them.
pub fn adopted_tabs(output: &Value) -> Vec<i64> {
    output["new_tabs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["adopted"] == true)
        .filter_map(|entry| entry["tab"].as_i64())
        .collect()
}

/// A call the waiting tool has already given up on, or a finished one kept past the window
/// in which a retried tool call could still pick up its result. A tool that waits longer for
/// somebody to take its call says so in `waiting` again and again: once it is gone, by a
/// restart for example, nobody may take the call any more.
pub fn stale(call: &Value, at: u64) -> bool {
    let waiting = since(call, "waiting");
    match call["state"].as_str() {
        Some("pending") => at > waiting.max(since(call, "created")) + OFFLINE_SECS,
        Some("offered") => at > waiting.max(since(call, "offered") + LEASE_SECS) + OFFLINE_SECS,
        Some("claimed") => at > since(call, "claimed") + ANSWER_SECS,
        _ => at > since(call, "created") + 10 * ANSWER_SECS,
    }
}

fn since(call: &Value, field: &str) -> u64 {
    call[field].as_u64().unwrap_or(0)
}

/// Whether a device last seen at `seen` counts as online at `at`.
pub fn recently_seen(seen: Option<u64>, at: u64) -> bool {
    seen.is_some_and(|seen| at <= seen + RECENT_SECS)
}

/// A one-time link code. The widget hands it to the extension programmatically, so it is
/// long rather than typeable.
pub fn link_code() -> String {
    format!(
        "blc_{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

/// A device secret, returned once to the extension.
pub fn device_secret() -> String {
    format!(
        "bds_{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

/// The address of one browser-extension install, exactly as a browser names it: Chrome's 32
/// letters a-p, or Firefox's random UUID. Anything else, a website above all, is refused.
pub fn extension_origin(text: &str) -> Option<&str> {
    let valid = match text.split_once("://")? {
        ("chrome-extension", id) => {
            id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b))
        }
        ("moz-extension", id) => {
            id.len() == 36
                && uuid::Uuid::try_parse(id).is_ok()
                && !id.bytes().any(|b| b.is_ascii_uppercase())
        }
        _ => false,
    };
    valid.then_some(text)
}

/// How the extension draws an agent on the page: its name, its avatar colour, and the widget
/// colours it saved for itself. `shipped` is the widget file without the agent's own values: an
/// accent the agent never changed is left out, so the avatar colour stands for it.
pub fn look(name: &str, avatar_color: &str, widget: &Value, shipped: &Value) -> Value {
    let accent = &widget["launcher"]["accent"];
    json!({
        "name": name.chars().take(60).collect::<String>(),
        "color": avatar_color,
        "accent": if *accent == shipped["launcher"]["accent"] { &Value::Null } else { accent },
        "background": widget["window"]["background"],
        "theme": widget["window"]["theme"],
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use serde_json::json;

    #[test]
    fn server_sites_keep_package_safe_hosts_only() {
        assert_eq!(
            super::server_sites(
                "https://Example.com/path, *.docs.rs\nbad!host.test, my_host.test, ünïcode.test"
            ),
            [
                "example.com",
                "docs.rs",
                "my_host.test",
                "xn--ncode-cta3g.test"
            ]
        );
        assert_eq!(
            super::server_sites(&"a.test ".repeat(SERVER_SITES_MAX + 1)).len(),
            SERVER_SITES_MAX
        );
    }
    #[test]
    fn a_link_for_the_person_is_known_however_it_is_written() {
        let origin = "https://app.example";
        for address in [
            "https://app.example/handover#token",
            "https://app.example/handover",
            "HTTPS://APP.Example./handover/?a=1",
            "http://app.example:8080//Handover",
            "https://app.example/x/../handover",
            "https://app.example/%68andover",
            "https://app.example/api/v3/handover/visit",
            " /handover#token",
        ] {
            assert!(opens_handover(address, origin), "{address}");
        }
        for address in [
            "https://app.example/app?tab=chat",
            "https://app.example/handovers",
            "https://app.example/wiki/handover",
            "https://other.example/handover",
            "https://app.example.other.test/handover",
            "",
        ] {
            assert!(!opens_handover(address, origin), "{address}");
        }
        assert!(!opens_handover("https://app.example/handover", ""));
    }
    #[test]
    fn navigation_to_the_app_origin_signs_in_unless_turned_off() {
        let origin = "https://app.example";
        let navigate = |url: &str| json!({"action":"navigate","url":url});
        assert!(signs_in(
            &navigate("https://app.example/app?tab=builds"),
            origin,
            &Value::Null
        ));
        assert!(signs_in(
            &navigate("https://app.example"),
            origin,
            &json!(true)
        ));
        assert!(!signs_in(
            &navigate("https://app.example/app"),
            origin,
            &json!(false)
        ));
        for url in [
            "https://app.example.evil/app",
            "https://app.example@evil.test/",
            "http://app.example/app",
            "https://other.example/",
        ] {
            assert!(!signs_in(&navigate(url), origin, &Value::Null), "{url}");
        }
        let signed_out =
            json!({"action":"navigate","url":"https://app.example/app","signed_in":false});
        assert!(!signs_in(&signed_out, origin, &Value::Null));
        assert!(!signs_in(
            &json!({"action":"read","url":"https://app.example/app"}),
            origin,
            &Value::Null
        ));
    }
    #[test]
    fn saved_sign_ins_belong_to_plain_https_origins() {
        assert_eq!(
            site_origin("https://Example.com:443/login?next=/").as_deref(),
            Some("https://example.com")
        );
        assert_eq!(
            site_origin("https://example.com:8443/").as_deref(),
            Some("https://example.com:8443")
        );
        for url in [
            "http://example.com/",
            concat!("https://", "user", ":", "pass", "@example.com/"),
            "javascript:alert(1)",
            "not a url",
        ] {
            assert_eq!(site_origin(url), None, "{url}");
        }
        let steps = json!([{"action":"type","vault":"pw"},{"action":"click"},{"vault":"code"},{"vault":"pw"}]);
        assert_eq!(step_vaults(&steps), ["pw", "code"]);
        assert!(step_vaults(&Value::Null).is_empty());
    }
    #[test]
    fn sites_accept_pasted_urls_and_wildcards() {
        assert_eq!(
            sites("https://crm.example.com/login; *.Example.org\nlocalhost:3000，nothost"),
            ["crm.example.com", "example.org", "localhost"]
        );
        assert!(sites("").is_empty());
    }

    /// Whatever way a blocked site is written, in the setting or in an address, it stays closed.
    #[test]
    fn a_blocked_site_is_closed_however_it_is_written() {
        assert_eq!(
            server_sites("Bücher.example, my_shop.example"),
            ["xn--bcher-kva.example", "my_shop.example"]
        );
        let wide = "bad\u{3002}example, *\u{ff0e}bad\u{ff0e}example\u{3002}";
        assert_eq!(server_sites(wide), ["bad.example", "bad.example"]);
        let settings = json!({"unrestricted":true,"block_sites":"bücher.example, bad.example"});
        let own = own_sites(&settings, &[], true);
        for url in [
            "https://bücher.example/",
            "https://www.xn--bcher-kva.example/",
            "https://bad.example./",
            "https://BAD.example/",
            "https://b%61d.example/",
        ] {
            assert!(own.refusal(url, true).is_some(), "{url}");
        }
        assert!(own.refusal("https://good.example/", true).is_none());
        // The longest setting there can be fits as a whole.
        let longest = "a.b,".repeat(SITES_MAX_CHARS / 4);
        assert_eq!(server_sites(&longest).len(), SITES_MAX_CHARS / 4);
    }

    #[test]
    fn site_standing_blocks_first_and_treats_an_empty_list_as_closed() {
        let allow = server_sites("example.com");
        let block = server_sites("bad.example.com");
        assert_eq!(
            site_standing("app.example.com", &allow, &block),
            SiteStanding::Allowed
        );
        assert_eq!(
            site_standing("x.bad.example.com", &allow, &block),
            SiteStanding::Blocked
        );
        assert_eq!(
            site_standing("badexample.com", &allow, &[]),
            SiteStanding::Missing
        );
        assert_eq!(site_standing("other.test", &[], &[]), SiteStanding::Missing);
        assert_eq!(
            site_standing("bad.example.com", &[], &block),
            SiteStanding::Blocked
        );
    }

    /// The own browser takes Browser Control's lists: a blocked subdomain of an allowed parent
    /// is refused when opened and, through the hosts the extension checks at every action, when
    /// a click reaches it; the old ability's `sites` and conversation grants are not read.
    #[test]
    fn the_own_browser_uses_browser_controls_lists() {
        let app = blocked_hosts("https://dev.webagent.live");
        let settings = json!({"allow_sites":"example.com","block_sites":"admin.example.com",
            "sites":"other.test","once_sites":["granted.test"]});
        let own = own_sites(&settings, &app, false);
        assert_eq!(own.allow, vec!["example.com"]);
        assert_eq!(own.block, vec!["admin.example.com"]);
        assert!(own.refusal("https://admin.example.com/x", false).is_some());
        assert!(own
            .refusal("https://deep.admin.example.com/", false)
            .is_some());
        // With a browser online that reads `blocked_sites`, the parent opens; the blocked host does not.
        assert_eq!(own.refusal("https://example.com/", true), None);
        assert!(own.refusal("https://admin.example.com/x", true).is_some());
        // The parent goes through the same steps as a real call: refused while no 0.14.0 browser is online, with its reason.
        let parent = own.refusal("https://example.com/", false).unwrap();
        assert!(parent.contains("blocks admin.example.com"), "{parent}");
        // The block list alone would not close it: that is how extension 0.14.0 and newer check.
        assert_eq!(
            site_standing("example.com", &own.allow, &own.block),
            SiteStanding::Allowed
        );
        assert_eq!(own.refusal("https://www.example.com/", false), None);
        let never = own.never(&app);
        assert!(never.contains(&"admin.example.com".to_owned()));
        assert!(never.contains(&"dev.webagent.live".to_owned()));
        // The extension refuses a tab on a host from `never` at every action, read and click too.
        assert!(forbidden_host("admin.example.com", &never).is_some());
        // Not the old ability's list, and not a conversation grant.
        for url in ["https://other.test/", "https://granted.test/"] {
            assert!(check_action(&json!({"action":"open","url":url}), &own.allow, &never).is_err());
        }
        // No allow list opens nothing.
        assert!(own_sites(&json!({}), &app, false).allow.is_empty());
    }

    /// The never-list is decided per browser that polls: one queued call reaches a 0.14.0
    /// browser with the app's hosts only, and an older one (or one with no version, also after
    /// the newer one went offline) with the blocked sites merged in.
    #[test]
    fn the_blocked_hosts_fallback_follows_the_polling_browsers_version() {
        let call = json!({"app_hosts": ["dev.example.org"],
            "blocked_hosts": ["dev.example.org", "admin.example.com"],
            "blocked_sites": ["admin.example.com"]});
        assert_eq!(
            offered_blocked_hosts(&call, Some("0.14.0")),
            Some(json!(["dev.example.org"]))
        );
        assert_eq!(
            offered_blocked_hosts(&call, Some("0.15.2")),
            Some(json!(["dev.example.org"]))
        );
        let merged = Some(json!(["dev.example.org", "admin.example.com"]));
        assert_eq!(offered_blocked_hosts(&call, Some("0.13.9")), merged);
        assert_eq!(offered_blocked_hosts(&call, None), merged);
        // Queued before `app_hosts` was stored: the merged list for every version.
        let old = json!({"blocked_hosts": ["dev.example.org", "admin.example.com"]});
        assert_eq!(offered_blocked_hosts(&old, Some("0.14.0")), merged);
        assert_eq!(offered_blocked_hosts(&json!({}), Some("0.14.0")), None);
        // An entry the extension would skip in `blocked_sites` stays in `blocked_hosts`.
        let odd = json!({"app_hosts": ["dev.example.org"],
            "blocked_hosts": ["dev.example.org", "a.example.com", "xn--bcher-kva.example", "-x.example", "b..example", "c_d.example", "intranet"],
            "blocked_sites": ["a.example.com", "xn--bcher-kva.example", "-x.example", "b..example", "c_d.example", "intranet"]});
        assert_eq!(
            offered_blocked_hosts(&odd, Some("0.14.0")),
            Some(json!([
                "dev.example.org",
                "b..example",
                "c_d.example",
                "intranet"
            ]))
        );
        assert!(plain_host(" A.Example.com. "));
        assert!(!plain_host("a.example.com.."));
    }

    #[test]
    fn browser_status_lists_the_own_browsers_sites_with_reasons() {
        let app = vec!["dev.example.org".to_owned()];
        let own = own_sites(
            &json!({"allow_sites": "example.com, localhost, dev.example.org, iana.org",
                "block_sites": "www.iana.org"}),
            &app,
            false,
        );
        let view = own.view(&app, false);
        assert_eq!(own.view(&app, true)["closed"], json!([]));
        // With a 0.14.0 browser online the open of a parent passes: blocked hosts are refused
        // by `refusal`, and the action check sees only the app's hosts.
        let open = json!({"action": "open", "url": "https://iana.org/"});
        assert!(check_action(&open, &own.allow, &app).is_ok());
        assert!(check_action(&open, &own.allow, &own.never(&app)).is_err());
        assert_eq!(view["allowed"], json!(["example.com", "iana.org"]));
        assert_eq!(view["blocked"], json!(["www.iana.org"]));
        let refused = view["refused"].as_array().unwrap();
        assert_eq!(refused.len(), 2);
        assert!(refused
            .iter()
            .all(|r| r["reason"].as_str().is_some_and(|w| !w.is_empty())));
        assert_eq!(view["closed"][0]["site"], "iana.org");
        assert!(view["closed"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("www.iana.org"));
        assert_eq!(view["closed"].as_array().unwrap().len(), 1);
    }

    /// The app's own address and private hosts stay refused in the own browser even when the
    /// allow list names them, as many agents do for the server browser.
    #[test]
    fn listed_app_and_private_hosts_stay_refused_in_the_own_browser() {
        let app = blocked_hosts("https://dev.webagent.live");
        let own = own_sites(
            &json!({"allow_sites":"dev.webagent.live, webagent.live, localhost, 10.0.0.1, box.ts.net, example.com"}),
            &app,
            false,
        );
        assert_eq!(own.allow, vec!["example.com"]);
        assert_eq!(own.refused.len(), 5);
        for url in [
            "https://dev.webagent.live/app",
            "http://localhost/",
            "http://10.0.0.1/",
        ] {
            assert!(
                check_action(
                    &json!({"action":"open","url":url}),
                    &own.allow,
                    &own.never(&app)
                )
                .is_err(),
                "{url}"
            );
        }
    }

    #[test]
    fn sites_cover_subdomains_only() {
        let list = sites("example.com");
        assert!(site_allowed("https://example.com/a", &list));
        assert!(site_allowed("https://app.example.com", &list));
        assert!(!site_allowed("https://badexample.com", &list));
        assert!(!site_allowed("https://example.com.evil.test", &list));
        assert!(!site_allowed("javascript:alert(1)", &list));
        assert!(!site_allowed("file:///etc/passwd", &list));
        assert!(!site_allowed("https://example.com", &[]));
    }

    #[test]
    fn actions_need_their_fields_and_listed_sites() {
        let list = sites("example.com");
        let ok = |args: Value| check_action(&args, &list, &[]).is_ok();
        assert!(ok(json!({"action":"open","url":"https://example.com"})));
        assert!(!ok(json!({"action":"navigate","url":"https://other.test"})));
        assert!(!ok(json!({"action":"click"})));
        assert!(ok(json!({"action":"click","ref":4})));
        assert!(!ok(json!({"action":"type","ref":4})));
        assert!(ok(json!({"action":"type","ref":4,"text":"hi"})));
        assert!(ok(json!({"action":"read"})));
        assert!(!ok(json!({"action":"eval"})));
    }

    #[test]
    fn the_app_itself_is_never_opened_even_when_listed() {
        let blocked = blocked_hosts("https://dev.webagent.live");
        assert_eq!(blocked, ["dev.webagent.live"]);
        let open = json!({"action":"open","url":"https://dev.webagent.live/app"});
        // Listed by hand: the server still refuses it.
        let listed = sites("dev.webagent.live, example.com");
        let refused = check_action(&open, &listed, &blocked).unwrap_err();
        assert!(refused.to_string().contains("own address"), "{refused}");
        // And the agent's list never keeps it, nor a parent or subdomain of it.
        let (allowed, dropped) = extension_sites(
            "dev.webagent.live webagent.live api.dev.webagent.live example.com",
            &blocked,
        );
        assert_eq!(allowed, ["example.com"]);
        assert_eq!(dropped.len(), 3);
        // The listed site on the same list still opens.
        let other = json!({"action":"open","url":"https://www.example.com/a"});
        assert!(check_action(&other, &allowed, &blocked).is_ok());
        let navigate = json!({"action":"navigate","url":"https://dev.webagent.live/app?tab=admin"});
        let handover = json!({"action":"open","url":"https://dev.webagent.live/handover#link"});
        assert!(check_action(&handover, &listed, &blocked).is_err());
        assert!(check_action(&navigate, &listed, &blocked).is_err());
    }

    #[test]
    fn site_lists_refuse_loopback_private_and_tailscale_hosts() {
        let blocked = blocked_hosts("https://dev.webagent.live");
        let (allowed, dropped) = extension_sites(
            "localhost, app.localhost, 127.0.0.1, 10.1.2.3, 192.168.1.10, 172.16.0.5, \
             169.254.169.254, 100.87.9.65, 0x7f.0.0.1, 2130706433.1, nas.local, \
             db.corp.internal, intranet, printer.lan, router.home.arpa, ar-server.tail1234.ts.net, \
             crm.example.com, docs.rs",
            &blocked,
        );
        assert_eq!(allowed, ["crm.example.com", "docs.rs"]);
        assert_eq!(dropped.len(), 15, "{dropped:?}");
        for host in ["[::1]", "::1", "[fe80::1]"] {
            assert_eq!(
                forbidden_host(host, &blocked),
                Some("an IP address"),
                "{host}"
            );
        }
        assert_eq!(forbidden_host("crm.example.com", &blocked), None);
        // Even an entry that slipped onto the list is refused at open and navigate.
        let raw = sites("192.168.1.10 nas.local");
        for url in ["http://192.168.1.10/admin", "https://nas.local/"] {
            let open = json!({"action":"open","url":url});
            assert!(check_action(&open, &raw, &blocked).is_err(), "{url}");
        }
    }

    #[test]
    fn extensions_older_than_the_minimum_are_refused() {
        let minimum = (0, 2, 0);
        // Every 0.1.0 install sends no version at all.
        assert!(!extension_supported(None, minimum));
        for old in [
            "0.1.0",
            "0.1.9",
            "",
            "0.2",
            "0.2.0.1",
            "x.y.z",
            "0.-1.0",
            "0.2.0-beta",
        ] {
            assert!(!extension_supported(Some(old), minimum), "{old}");
        }
        for new in ["0.2.0", "0.3.0", "1.0.0", " 0.10.2 "] {
            assert!(extension_supported(Some(new), minimum), "{new}");
        }
        assert!(!extension_supported(Some("0.3.0"), (0, 3, 1)));
    }

    #[test]
    fn members_need_consent_per_listed_site() {
        let list = sites("example.com, crm.test");
        let open = |url: &str| json!({"action":"open","url":url});
        // Nothing agreed: open names the entry, page actions are refused, tabs/close are not.
        assert_eq!(
            consent_refusal(&open("https://www.example.com/a"), &list, &[]),
            Err("example.com".to_owned())
        );
        assert_eq!(
            consent_refusal(&json!({"action":"read"}), &list, &[]),
            Err(String::new())
        );
        assert_eq!(
            consent_refusal(&json!({"action":"click","ref":3}), &list, &[]),
            Err(String::new())
        );
        assert!(consent_refusal(&json!({"action":"tabs"}), &list, &[]).is_ok());
        assert!(consent_refusal(&json!({"action":"close"}), &list, &[]).is_ok());
        // Agreed to example.com: it and its subdomains open, crm.test still needs consent.
        let agreed = vec!["example.com".to_owned()];
        assert!(consent_refusal(&open("https://app.example.com/"), &list, &agreed).is_ok());
        assert!(consent_refusal(&json!({"action":"read"}), &list, &agreed).is_ok());
        assert_eq!(
            consent_refusal(
                &json!({"action":"navigate","url":"https://crm.test/x"}),
                &list,
                &agreed
            ),
            Err("crm.test".to_owned())
        );
        assert_eq!(
            site_entry("https://APP.example.com./", &list),
            Some("example.com".to_owned())
        );
        assert_eq!(site_entry("https://badexample.com/", &list), None);
    }

    #[test]
    fn any_site_opens_public_websites_and_nothing_else() {
        let app = ["app.test".to_owned()];
        let on = json!({"unrestricted":true,"allow_sites":"shop.test, app.test","block_sites":"bad.shop.test"});
        assert!(unrestricted(&on, false) && !unrestricted(&on, true));
        for off in [
            json!({}),
            json!({"unrestricted":"true"}),
            json!({"unrestricted":false}),
        ] {
            assert!(!unrestricted(&off, false), "{off}");
        }
        // The text of a site list never means every site.
        assert!(server_sites("*, *.").is_empty() && sites("*, https://*/, *.").is_empty());
        let own = own_sites(&on, &app, true);
        assert_eq!(own.allow, [ANY_SITE, "shop.test"]);
        assert_eq!(named_sites(&own.allow), ["shop.test"]);
        let open = |url: &str| check_action(&json!({"action":"open","url":url}), &own.allow, &app);
        assert!(open("https://other.test/a").is_ok() && open("http://www.shop.test").is_ok());
        for url in [
            "https://app.test/",
            "https://www.app.test/",
            "http://10.0.0.1/",
            "http://localhost/",
            "https://box.internal/",
            "file:///etc/passwd",
        ] {
            assert!(open(url).is_err(), "{url}");
        }
        assert!(own.refusal("https://bad.shop.test/", true).is_some());
        assert_eq!(
            site_standing("bad.shop.test", &own.allow, &own.block),
            SiteStanding::Blocked
        );
        assert!(only_any_site("https://other.test/", &own.allow));
        assert!(!only_any_site("https://www.shop.test/", &own.allow));
        let view = own.view(&app, true);
        assert_eq!(
            (&view["unrestricted"], &view["allowed"]),
            (&json!(true), &json!(["shop.test"]))
        );
        let listed = own_sites(&on, &app, false).view(&app, true);
        assert!(listed["unrestricted"].is_null());
    }

    #[test]
    fn any_site_is_agreed_to_one_website_at_a_time() {
        let any = [ANY_SITE.to_owned(), "shop.test".to_owned()];
        let open = |url: &str, agreed: &[&str]| {
            let agreed: Vec<String> = agreed.iter().map(|site| (*site).to_owned()).collect();
            consent_refusal(&json!({"action":"open","url":url}), &any, &agreed)
        };
        assert_eq!(open("https://www.shop.test/", &[]), Err("shop.test".into()));
        assert_eq!(open("https://a.news.test/", &[]), Err("a.news.test".into()));
        assert!(open("https://a.news.test/", &["news.test"]).is_ok());
        assert!(open("https://a.news.test/", &["shop.test"]).is_err());
        // An agreement never stands for every website.
        assert!(open("https://a.news.test/", &[ANY_SITE]).is_err());
    }

    #[test]
    fn a_site_open_to_everyone_goes_to_a_browser_that_knows_it() {
        let call = json!({"shared":true,"any_site":true});
        assert!(!offered_to(&call, "d", None, Some("0.15.0")));
        assert!(offered_to(&call, "d", None, Some("0.16.0")));
        assert!(offered_to(
            &json!({"shared":true}),
            "d",
            None,
            Some("0.15.0")
        ));
    }

    #[test]
    fn offered_calls_return_after_their_lease() {
        let offered = json!({"state":"offered","offered":1000,"created":990});
        assert!(!open(&offered, 1000 + LEASE_SECS));
        assert!(open(&offered, 1001 + LEASE_SECS));
        assert!(open(&json!({"state":"pending","created":1000}), 1000));
        assert!(!open(&json!({"state":"claimed","claimed":1000}), 99_999));
        assert!(stale(
            &json!({"state":"pending","created":1000}),
            1001 + OFFLINE_SECS
        ));
        // One whose tool still waits for the person to open the app again.
        for state in ["pending", "offered"] {
            let call = json!({"state":state,"created":1000,"offered":1000,"waiting":1120});
            assert!(!stale(&call, 1150) && stale(&call, 1151), "{state}");
        }
        assert!(!stale(
            &json!({"state":"replied","created":1000}),
            1000 + ANSWER_SECS
        ));
    }

    #[test]
    fn only_an_exact_extension_address_is_an_extension_origin() {
        let chrome = "chrome-extension://abcdefghijklmnopabcdefghijklmnop";
        let firefox = "moz-extension://11111111-2222-3333-4444-55555555abcd";
        assert_eq!(extension_origin(chrome), Some(chrome));
        assert_eq!(extension_origin(firefox), Some(firefox));
        for refused in [
            "",
            "moz-extension:",
            "chrome-extension://*",
            "https://example.com",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnoz",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop https://evil.test",
            "moz-extension://11111111-2222-3333-4444-55555555ABCD",
            "moz-extension://11111111-2222-3333-4444-55555555abcd; script-src *",
        ] {
            assert_eq!(extension_origin(refused), None, "{refused}");
        }
    }

    #[test]
    fn a_look_carries_only_the_accent_the_agent_chose() {
        let shipped =
            json!({"window":{"background":null,"theme":null},"launcher":{"accent":"#4f46e5"}});
        let plain = look("Nova", "#0a7d55", &shipped, &shipped);
        assert_eq!(plain["accent"], Value::Null);
        assert_eq!(plain["color"], "#0a7d55");
        let own = json!({"window":{"background":{"light":"#fff","dark":"#111"},"theme":"light"},
            "launcher":{"accent":{"light":"#aa0000","dark":"#ff5555"}}});
        let chosen = look(&"n".repeat(200), "", &own, &shipped);
        assert_eq!(chosen["accent"]["light"], "#aa0000");
        assert_eq!(chosen["background"]["dark"], "#111");
        assert_eq!(chosen["theme"], "light");
        assert_eq!(chosen["name"].as_str().unwrap().len(), 60);
    }

    #[test]
    fn codes_and_secrets_are_distinct_and_long() {
        assert_ne!(link_code(), link_code());
        assert_eq!(device_secret().len(), 68);
    }

    #[test]
    fn another_owners_agent_reaches_only_tabs_its_chat_opened() {
        for action in ["tabs", "close"] {
            assert_eq!(
                confine_to_opened(&json!({"action":action}), &[]),
                Err(OTHER_OWNER_TABS)
            );
        }
        let open = json!({"action":"open","url":"https://crm.test"});
        assert_eq!(confine_to_opened(&open, &[]), Ok((open.clone(), None)));
        // A lost or empty record refuses; never the extension's current tab.
        assert!(confine_to_opened(&json!({"action":"read"}), &[]).is_err());
        let opened = [
            json!({"tab":3,"device":"laptop","boot":"b1"}),
            json!({"tab":7,"device":"desktop","boot":"b2"}),
        ];
        let (args, pin) = confine_to_opened(&json!({"action":"read"}), &opened).unwrap();
        assert_eq!(args["tab"], 7);
        assert_eq!(pin, Some(json!({"device":"desktop","boot":"b2"})));
        // A tab her own agents opened is refused.
        assert!(confine_to_opened(&json!({"action":"click","ref":1,"tab":9}), &opened).is_err());
        let (args, pin) =
            confine_to_opened(&json!({"action":"click","ref":1,"tab":3}), &opened).unwrap();
        assert_eq!(args["tab"], 3);
        assert_eq!(pin, Some(json!({"device":"laptop","boot":"b1"})));
    }

    #[test]
    fn another_owners_call_goes_only_to_an_extension_that_keeps_tabs_apart() {
        let confined = json!({"confined": true});
        assert!(offered_to(&confined, "d1", Some("b1"), Some("0.7.2")));
        assert!(offered_to(&confined, "d1", Some("b1"), Some("0.8.0")));
        assert!(!offered_to(&confined, "d1", Some("b1"), Some("0.7.1")));
        assert!(!offered_to(&confined, "d1", None, Some("0.7.2")));
        assert!(!offered_to(&confined, "d1", Some("b1"), None));
        // The person's own agents' calls go to any extension.
        let own = json!({"confined": false});
        assert!(offered_to(&own, "d1", None, Some("0.6.0")));
        // A pin still holds for a confined call.
        let pinned = json!({"confined": true, "pin": {"device": "d1", "boot": "b1"}});
        assert!(offered_to(&pinned, "d1", Some("b1"), Some("0.7.2")));
        assert!(!offered_to(&pinned, "d1", Some("b2"), Some("0.7.2")));
        assert!(!offered_to(&pinned, "d2", Some("b1"), Some("0.7.2")));
    }

    #[test]
    fn a_browser_control_call_goes_only_to_a_new_enough_extension() {
        let shared = json!({"confined": false, "shared": true});
        // An old browser polling first is passed over; the new one gets it.
        assert!(!offered_to(&shared, "old", None, Some("0.9.9")));
        assert!(!offered_to(&shared, "old", None, Some("0.2.0")));
        assert!(!offered_to(&shared, "old", None, None));
        assert!(offered_to(&shared, "new", None, Some("0.10.0")));
        let draft = json!({"shared":true,"draft":"browser_own_draft:u:a"});
        assert!(!offered_to(&draft, "old", None, Some("0.18.1")));
        assert!(offered_to(&draft, "new", None, Some("0.19.0")));
        // A call queued before the old Browser Extension ability was removed still goes to 0.2.0.
        assert!(offered_to(
            &json!({"confined": false}),
            "old",
            None,
            Some("0.2.0")
        ));
    }

    #[test]
    fn a_pinned_call_goes_only_to_the_browser_run_that_opened_its_tab() {
        let pin = json!({"device":"laptop","boot":"b1"});
        assert!(pin_admits(&pin, "laptop", Some("b1")));
        // Her other browser, the same browser after a restart, or an extension sending no run id.
        assert!(!pin_admits(&pin, "desktop", Some("b1")));
        assert!(!pin_admits(&pin, "laptop", Some("b2")));
        assert!(!pin_admits(&pin, "laptop", None));
        assert!(pin_admits(&Value::Null, "desktop", None));
    }
}

#[cfg(test)]
mod adopted_tabs_tests {
    use super::adopted_tabs;
    use serde_json::json;

    #[test]
    fn only_adopted_tabs_with_an_id_are_kept() {
        let output = json!({"new_tabs":[
            {"tab":7,"url":"https://a.example/","title":"A","adopted":true,"current":false},
            {"tab":8,"host":"b.example","adopted":false,"note":"not on the list"},
            {"adopted":false,"note":"The page opened a popup window; ..."},
            {"tab":"9","adopted":true},
            {"url":"https://c.example/","adopted":true}
        ]});
        assert_eq!(adopted_tabs(&output), vec![7]);
        assert!(adopted_tabs(&json!({})).is_empty());
        assert!(adopted_tabs(&json!({"new_tabs":"x"})).is_empty());
    }
}
