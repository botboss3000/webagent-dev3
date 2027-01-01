//! Which addresses the browser inside the app may ask for a visitor, somebody without an account
//! (docs/browser-visitors.md). The owner's lists decide about every request, not only about the
//! pages: the sites that may be opened, and the helper addresses that only supply files to them.
use crate::{covered, forbidden_host, own_sites, site_standing, OwnSites, SiteStanding};
use serde_json::Value;

/// Browser Control's setting with the helper addresses.
pub const HELPERS_SETTING: &str = "helper_sites";

/// One helper address: exactly this host, or its subdomains too where the owner wrote `*.host`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Helper {
    host: String,
    wide: bool,
}

/// The helper addresses in the setting's text, separated like the site lists. Pasted schemes,
/// paths and ports are dropped; an entry that is no public name with a dot is left out.
fn helpers(setting: &str, app_hosts: &[String]) -> Vec<Helper> {
    setting
        .split(|c: char| matches!(c, ',' | ';' | '\u{ff0c}' | '\u{3001}') || c.is_whitespace())
        .filter_map(|entry| {
            let entry = entry.trim();
            let entry = entry.split_once("://").map_or(entry, |(_, rest)| rest);
            let (wide, name) = match entry.strip_prefix("*.") {
                Some(name) => (true, name),
                None => (false, entry),
            };
            let name = name.split(['/', ':', '?', '#']).next()?;
            let host = host_of(&format!("https://{name}/"))?;
            let public = host.contains('.')
                && !host.contains('*')
                && forbidden_host(&host, app_hosts).is_none();
            public.then_some(Helper { host, wide })
        })
        .collect()
}

/// The host of an http or https address, without the dot a name may end with.
fn host_of(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

/// What a request is for, as far as it says so itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// Opens a page.
    Page,
    /// A file, a part of a page or a live connection.
    Part,
}

/// The lists of one agent as they count for a visitor.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct VisitorSites {
    /// The sites by name, never [`crate::ANY_SITE`], and the blocked ones.
    pub sites: OwnSites,
    helpers: Vec<Helper>,
}

impl VisitorSites {
    /// From Browser Control's saved `settings`. Unrestricted is not read: it never counts here.
    #[must_use]
    pub fn new(settings: &Value, app_hosts: &[String]) -> Self {
        let mut sites = own_sites(settings, app_hosts, false);
        let block = sites.block.clone();
        // A name without a dot would stand for a whole ending such as `com`.
        sites.allow.retain(|site| {
            site.contains('.') && site_standing(site, &[], &block) != SiteStanding::Blocked
        });
        let text = settings[HELPERS_SETTING].as_str().unwrap_or("");
        Self {
            sites,
            helpers: helpers(text, app_hosts),
        }
    }

    /// Whether visitors have a browser with this agent at all: only with a site to open.
    #[must_use]
    pub fn open(&self) -> bool {
        !self.sites.allow.is_empty()
    }

    /// Adds the sites approved in the visitor's chat. Without a site of the agent's own they open
    /// nothing.
    #[must_use]
    pub fn with(mut self, approved: Vec<String>, app_hosts: &[String]) -> Self {
        if self.open() {
            for host in approved {
                if host.contains('.')
                    && forbidden_host(&host, app_hosts).is_none()
                    && !self.sites.allow.contains(&host)
                {
                    self.sites.allow.push(host);
                }
            }
        }
        self
    }

    /// Whether the visitor's browser may ask for `url`. The app's own, private and blocked
    /// addresses stay closed, also when they are listed.
    #[must_use]
    pub fn may_ask(&self, url: &str, purpose: Purpose, app_hosts: &[String]) -> bool {
        let Some(host) = host_of(url).filter(|_| self.open()) else {
            return false;
        };
        if forbidden_host(&host, app_hosts).is_some() {
            return false;
        }
        match site_standing(&host, &self.sites.allow, &self.sites.block) {
            SiteStanding::Blocked => false,
            SiteStanding::Allowed => true,
            SiteStanding::Missing => {
                purpose == Purpose::Part
                    && self.helpers.iter().any(|helper| {
                        host == helper.host || (helper.wide && covered(&host, &helper.host))
                    })
            }
        }
    }

    /// The blocked entries that lie within a listed site: the others say nothing a visitor needs.
    #[must_use]
    pub fn blocked_within(&self) -> Vec<String> {
        let within = |entry: &&String| self.sites.allow.iter().any(|site| covered(entry, site));
        self.sites.block.iter().filter(within).cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const APP: &str = "app.example.org";

    fn may(settings: &Value, url: &str, purpose: Purpose) -> bool {
        let own = [APP.to_owned()];
        VisitorSites::new(settings, &own).may_ask(url, purpose, &own)
    }

    #[test]
    fn a_visitor_reaches_listed_sites_and_helpers_only_for_files() {
        let settings = json!({"allow_sites":"shop.example, Bücher.example",
            "helper_sites":"cdn.example; *.img.example https://Fonts.example:443/x?y",
            "block_sites":"admin.shop.example"});
        for url in [
            "https://shop.example/",
            "http://www.SHOP.example./a",
            "https://xn--bcher-kva.example/",
        ] {
            assert!(may(&settings, url, Purpose::Page), "{url}");
            assert!(may(&settings, url, Purpose::Part), "{url}");
        }
        for url in [
            "https://cdn.example/a.js",
            "https://CDN.example./a.js",
            "https://a.b.img.example/",
            "https://img.example/",
            "https://fonts.example/",
        ] {
            assert!(may(&settings, url, Purpose::Part), "{url}");
            assert!(!may(&settings, url, Purpose::Page), "helper page {url}");
        }
        for url in [
            "https://other.example/",
            "https://a.cdn.example/",
            "https://notshop.example/",
            "https://shop.example.evil.example/",
            "https://shop.example@evil.example/",
            "https://evil.example/shop.example",
            "https://evil.example\\@shop.example/",
            "https://admin.shop.example/",
            "https://x.admin.shop.example./",
            "ftp://shop.example/",
            "file:///shop.example",
            "shop.example",
            "",
        ] {
            assert!(!may(&settings, url, Purpose::Part), "{url}");
        }
    }

    #[test]
    fn nothing_listed_opens_nothing_whatever_else_is_set() {
        for settings in [
            json!({}),
            json!({"unrestricted":true}),
            json!({"unrestricted":true,"helper_sites":"cdn.example"}),
            json!({"allow_sites":"*, com, localhost, 10.0.0.1, app.example.org, example.org"}),
            json!({"allow_sites":"shop.example","block_sites":"shop.example"}),
            json!({"allow_sites":"a.shop.example","block_sites":"shop.example"}),
        ] {
            let own = [APP.to_owned()];
            let lists = VisitorSites::new(&settings, &own).with(vec!["news.example".into()], &own);
            assert!(!lists.open(), "{settings}");
            for url in ["https://news.example/", "https://cdn.example/"] {
                assert!(!lists.may_ask(url, Purpose::Part, &own), "{settings} {url}");
            }
        }
    }

    #[test]
    fn closed_addresses_stay_closed_when_they_are_listed() {
        let settings = json!({"unrestricted":true,
            "allow_sites":"shop.example, app.example.org, 127.0.0.1, router.local, bad.example",
            "helper_sites":"app.example.org, *.example.org, 10.0.0.1, printer.local, *.com, bad.example, *",
            "block_sites":"bad.example"});
        assert!(may(&settings, "https://shop.example/", Purpose::Page));
        for url in [
            "https://app.example.org/",
            "https://x.app.example.org/",
            "https://example.org/",
            "http://127.0.0.1/",
            "http://2130706433/",
            "http://0x7f.1/",
            "http://10.0.0.1/",
            "http://[::1]/",
            "http://router.local/",
            "http://printer.local/",
            "https://bad.example/",
            "https://anything.com/",
            "https://unlisted.example/",
        ] {
            assert!(!may(&settings, url, Purpose::Part), "{url}");
        }
    }

    #[test]
    fn approved_sites_come_on_top_and_blocked_ones_stay_blocked() {
        let own = [APP.to_owned()];
        let settings =
            json!({"allow_sites":"shop.example","block_sites":"bad.example, x.shop.example"});
        let approved = ["news.example", "bad.example", APP, "com"].map(str::to_owned);
        let lists = VisitorSites::new(&settings, &own).with(approved.to_vec(), &own);
        let may = |url: &str| lists.may_ask(url, Purpose::Page, &own);
        assert!(may("https://www.news.example/") && may("https://shop.example/"));
        for url in [
            "https://bad.example/",
            "https://app.example.org/",
            "https://other.com/",
        ] {
            assert!(!may(url), "{url}");
        }
        assert_eq!(lists.blocked_within(), ["bad.example", "x.shop.example"]);
    }
}
