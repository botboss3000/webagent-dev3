//! Browser Control in the browser inside the app, on the person's own device
//! (docs/browser-page.md): the action a tool call becomes there, the websites it may use, and
//! which of the person's open app pages takes it. Nothing falls back to the server browser.

use crate::{own, own_sites, site_allowed, OwnSites, OFFLINE_SECS};
use serde_json::Value;

/// How often a waiting page looks for a call, and how long a call waits for the page that
/// worked last before any other page of the person's may take it.
pub const LOOK_MS: u64 = 500;
pub const PREFERRED_SECS: u64 = 5;

/// Where the calls for the page browser of `user` with `agent` are kept, followed by the call's id.
pub fn calls(user: &str, agent: &str) -> String {
    format!("browser_page_call:{user}:{agent}:")
}

/// Where the app's pages that `user` has open with `agent` are noted: `{seen, page}`, when one
/// last asked for work and which one last took a call.
pub fn seen(user: &str, agent: &str) -> String {
    format!("browser_page_seen:{user}:{agent}")
}

/// Whether a page asked for work recently enough to be there at `at`.
pub fn is_open(seen: &Value, at: u64) -> bool {
    seen["seen"]
        .as_u64()
        .is_some_and(|seen| at <= seen + OFFLINE_SECS)
}

/// Whether the call `call` nobody has taken may go to `page` at `at`: at once to the page that
/// worked last, which has the agent's tabs, and to every other one a little later.
pub fn offered_to(call: &Value, page: &str, last: Option<&str>, at: u64) -> bool {
    last.is_none_or(|last| last == page)
        || at >= call["created"].as_u64().unwrap_or(0) + PREFERRED_SECS
}

/// The action a call of the shared tool `tool` becomes, or why it cannot run there: the same
/// ones as in the person's own browser ([`own::extension_call`]).
///
/// # Errors
/// The reason, for the agent.
pub fn action(tool: &str, args: &Value) -> Result<Value, String> {
    own::extension_call(tool, args).map_err(|why| {
        why.replace("the person's own browser", "the browser inside the app")
            .replace("your own browser", "the browser inside the app")
    })
}

/// The websites an agent with Browser Control's `settings` may use there: its saved lists, and
/// the sites the person allowed for a while through `request_site` (`allowed`).
pub fn sites(settings: &Value, app_hosts: &[String], allowed: Vec<String>) -> OwnSites {
    let mut sites = own_sites(settings, app_hosts);
    for host in allowed {
        if !sites.allow.contains(&host) && crate::forbidden_host(&host, app_hosts).is_none() {
            sites.allow.push(host);
        }
    }
    sites
}

/// Why `call` ([`action`]) must not be sent to the person's page, or `None`. The page checks the
/// websites again at every action, since a page can lead anywhere.
pub fn refusal(call: &Value, sites: &OwnSites, app_hosts: &[String]) -> Option<String> {
    if sites.allow.is_empty() {
        return Some("No sites are allowed for this agent yet; ask for one with request_site, or the agent's owner adds them in Browser Control's settings.".into());
    }
    let url = call["url"].as_str()?;
    let host = url::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned));
    if let Some(why) = host.and_then(|host| crate::forbidden_host(&host, app_hosts)) {
        return Some(format!("{url} is {why}; the agent never opens it"));
    }
    sites.refusal(url, true).or_else(|| {
        (!site_allowed(url, &sites.allow)).then(|| {
            format!("{url} is not on this agent's allowed sites; ask for it with request_site")
        })
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use serde_json::json;

    #[test]
    fn refusals_name_the_browser_that_is_used() {
        for (tool, args) in [
            ("browser_read", json!({"action":"screenshot"})),
            ("browser_read", json!({"action":"allowed_sites"})),
            (
                "browser_read",
                json!({"action":"navigate","url":"https://a.test","selector":"p"}),
            ),
            ("browser_input", json!({"action":"click"})),
            ("browser_input", json!({"action":"click","ref":"x"})),
            (
                "browser_input",
                json!({"action":"type","ref":1,"vault":"a"}),
            ),
            ("browser_sign_in", json!({"action":"fill"})),
            ("browser_test", json!({"action":"measure"})),
        ] {
            let why = action(tool, &args).unwrap_err();
            assert!(why.contains("the browser inside the app"), "{why}");
            assert!(!why.contains("own browser"), "{why}");
        }
        let click = action("browser_input", &json!({"action":"click","ref":"[24]"})).unwrap();
        assert_eq!(click, json!({"action":"click","ref":24}));
    }

    #[test]
    fn only_allowed_websites_are_opened() {
        let app = ["app.example".to_owned()];
        let settings = json!({"allow_sites":"shop.example, app.example","block_sites":"admin.shop.example, bad.example"});
        let extra = ["news.example", "10.0.0.1", "bad.example", "shop.example"];
        let sites = sites(&settings, &app, extra.map(str::to_owned).to_vec());
        assert_eq!(sites.allow, ["shop.example", "news.example", "bad.example"]);
        let why = |url: &str| refusal(&json!({"action":"open","url":url}), &sites, &app);
        for url in [
            "https://shop.example/a",
            "http://www.shop.example",
            "https://news.example",
        ] {
            assert_eq!(why(url), None, "{url}");
        }
        for (url, part) in [
            ("https://admin.shop.example", "blocked sites"),
            ("https://bad.example", "blocked sites"),
            ("https://app.example/app", "never opens"),
            ("http://127.0.0.1/", "never opens"),
            ("https://other.example", "request_site"),
            ("file:///etc/passwd", "request_site"),
        ] {
            let why = why(url).unwrap();
            assert!(why.contains(part), "{url}: {why}");
        }
        assert_eq!(refusal(&json!({"action":"read"}), &sites, &app), None);
        assert!(refusal(&json!({"action":"read"}), &OwnSites::default(), &app).is_some());
    }

    #[test]
    fn the_page_that_worked_last_goes_first() {
        let call = json!({"created":100});
        assert!(offered_to(&call, "a", None, 100));
        assert!(offered_to(&call, "a", Some("a"), 100));
        assert!(!offered_to(&call, "b", Some("a"), 104));
        assert!(offered_to(&call, "b", Some("a"), 105));
        assert!(is_open(&json!({"seen":100}), 130) && !is_open(&json!({"seen":100}), 131));
        assert!(!is_open(&Value::Null, 0));
    }
}
