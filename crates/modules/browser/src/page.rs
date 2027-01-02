//! Browser Control in the browser inside the app, on the person's own device
//! (docs/browser-page.md): the action a tool call becomes there, the websites it may use, and
//! which of the person's open app pages takes it. Only the setting `page_server` lets its run go on in the
//! server browser when the app stays closed (docs/browser-page-away.md).

use crate::{own, own_sites, site_allowed, OwnSites, OFFLINE_SECS};
use serde_json::{json, Value};

/// How often a waiting page looks for a call.
pub const LOOK_MS: u64 = 500;
/// How long a call waits for the best page of the person's before a second best one may take it,
/// and before any other may.
pub const NEXT_SECS: u64 = 2;
pub const PREFERRED_SECS: u64 = 5;
/// How long the page that last worked for a chat, which has its tabs, goes first for that chat.
pub const WORKED_SECS: u64 = 120;

/// Where the calls for the page browser of `user` with `agent` are kept, followed by the call's id.
pub fn calls(user: &str, agent: &str) -> String {
    format!("browser_page_call:{user}:{agent}:")
}

/// Where the app's pages that `user` has open with `agent` are noted: `{seen, page, chats}`, when
/// one last asked for work, which one last took a call, and for each chat of late which one
/// worked for it and when ([`took`]).
pub fn seen(user: &str, agent: &str) -> String {
    format!("browser_page_seen:{user}:{agent}")
}

/// Why a call failed on the page, in one fixed word for the result's `error_kind`: the error's own text
/// can quote a website, so it never reaches the issue list, and this names the cause there.
/// `page_held` and `page_not_agreed` are the person's own choice.
const TROUBLES: [&str; 20] = [
    "page_busy",
    "page_changing",
    "page_control",
    "page_engine",
    "page_failed",
    "page_held",
    "page_no_picture",
    "page_no_tab",
    "page_none_open",
    "page_not_agreed",
    "page_not_opened",
    "page_not_started",
    "page_other_agent",
    "page_refused",
    "page_restarted",
    "page_site",
    "page_tabs_full",
    "page_too_large",
    "page_used",
    "page_unknown",
];

/// The one of them a page's answer names with `kind`; `page_unknown` for anything else, as from a
/// window opened before this was known.
pub fn trouble(kind: &Value) -> &'static str {
    TROUBLES
        .into_iter()
        .find(|known| kind == known)
        .unwrap_or("page_unknown")
}

/// Where the draft check in the page browser of `user` with `agent` is noted: its view-only
/// sign-in, its run, chat and task, and its end. One at a time; the newest counts.
pub fn draft(user: &str, agent: &str) -> String {
    format!("browser_page_draft:{user}:{agent}")
}

/// Whether the address `url` is an https page of one of `hosts` themselves.
pub fn leads_to(url: &Value, hosts: &[String]) -> bool {
    url.as_str()
        .and_then(|url| url::Url::parse(url).ok())
        .is_some_and(|url| {
            url.scheme() == "https"
                && url
                    .host_str()
                    .is_some_and(|to| hosts.iter().any(|host| host == to))
        })
}

/// `url`, a page of this app, with the chat beside it set to the conversation `sid`. Without one
/// the app shows the person's latest conversation there, which a draft check may not open.
pub fn beside_chat(url: &str, sid: &str) -> String {
    let (address, part) = url
        .split_once('#')
        .map_or((url, None), |(address, part)| (address, Some(part)));
    let query = address.split_once('?').map(|(_, query)| query);
    let page = |path: &str| {
        address
            .split('?')
            .next()
            .is_some_and(|at| at.contains(path))
    };
    let named =
        query.is_some_and(|query| query.split('&').any(|pair| pair.starts_with("session_id=")));
    if named || page("/chat/") || !(page("/app") || page("/agent/")) {
        return url.to_owned();
    }
    let join = if query.is_some() { '&' } else { '?' };
    let part = part.map(|part| format!("#{part}")).unwrap_or_default();
    format!("{address}{join}session_id={sid}{part}")
}

/// Whether a page asked for work recently enough to be there at `at`.
pub fn is_open(seen: &Value, at: u64) -> bool {
    seen["seen"]
        .as_u64()
        .is_some_and(|seen| at <= seen + OFFLINE_SECS)
}

/// Notes in `seen` that `page` took a call of `session` at `at`.
pub fn took(seen: &mut Value, page: &str, session: &str, at: u64) {
    if !seen.is_object() {
        *seen = json!({});
    }
    seen["seen"] = json!(at);
    seen["page"] = json!(page);
    if !seen["chats"].is_object() {
        seen["chats"] = json!({});
    }
    if let Some(chats) = seen["chats"].as_object_mut() {
        chats.retain(|_, worked| lately(worked, at));
        chats.insert(session.to_owned(), json!({"page":page,"at":at}));
    }
}

/// How many minutes a call waits for the person to have the app open again: the agent's setting.
pub fn away_minutes(settings: &Value) -> u64 {
    let minutes = settings["app_wait_minutes"].as_f64().unwrap_or(2.0);
    minutes.clamp(1.0, 10.0) as u64
}

/// Where a chat's record of the app's own page is kept: `told`, when its agent was asked to say that
/// the app must stay open, and `missed`, the run that last waited for the app in vain and until when.
pub fn chat(session: &str) -> String {
    format!("browser_page_chat:{session}")
}

/// Whether `run` already waited in vain and no page asked for work since: another call of it
/// need not wait again. `chat` is the chat's record, `seen` the one of the person's open pages.
pub fn still_away(chat: &Value, seen: &Value, run: &str) -> bool {
    chat["missed"]["run"] == run
        && chat["missed"]["until"].as_u64() > Some(seen["seen"].as_u64().unwrap_or(0))
}

/// What the agent hears when the app stayed closed; `waited` minutes, or `None` when an earlier
/// call of its run did the waiting.
pub fn away(waited: Option<u64>) -> String {
    let waited = match waited {
        Some(1) => " for 1 minute".to_owned(),
        Some(minutes) => format!(" for {minutes} minutes"),
        None => String::new(),
    };
    format!("The browser runs inside the app on the person's device, and no open page of the app answered{waited}: they closed it, left this chat or lost the connection. Nothing was done. Do not call the browser again now. First finish what needs no browser. Then end your turn: say what is done, what is left, and that you go on when they are back in this chat and press Continue or send a message.")
}

/// The most tabs whose addresses are kept for going on in another browser, and the longest address.
const KEPT_TABS: usize = 8;
const KEPT_ADDRESS: usize = 2000;

/// Notes in the chat's record `chat` the address in `output`, a result about one tab of `user`, the
/// newest last, and drops a tab that was closed. True when that changed anything.
pub fn note_address(chat: &mut Value, user: &str, output: &Value) -> bool {
    if let Some(closed) = output["closed"].as_i64() {
        let Some(tabs) = chat["tabs"].as_array_mut() else {
            return false;
        };
        let before = tabs.len();
        tabs.retain(|kept| kept["tab"] != closed || kept["user"] != user);
        return tabs.len() != before;
    }
    let (Some(tab), Some(url)) = (output["tab"].as_i64(), output["url"].as_str()) else {
        return false;
    };
    if !url.starts_with("http") || url.len() > KEPT_ADDRESS {
        return false;
    }
    let mut tabs = chat["tabs"].as_array().cloned().unwrap_or_default();
    let entry = json!({"tab":tab,"url":url,"user":user});
    if tabs.last() == Some(&entry) {
        return false;
    }
    tabs.retain(|kept| kept["tab"] != tab || kept["user"] != user);
    tabs.push(entry);
    let skip = tabs.len().saturating_sub(KEPT_TABS);
    chat["tabs"] = json!(&tabs[skip..]);
    true
}

/// What was open when a run for `user` moved, `tabs` as [`note_address`] kept them: only that
/// person's own, since others in the chat have theirs.
pub(crate) fn last_open(tabs: &Value, user: &str) -> String {
    let open: Vec<&str> = tabs
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .filter(|tab| tab["user"] == user)
        .filter_map(|tab| tab["url"].as_str())
        .collect();
    if open.is_empty() {
        "No page was open.".to_owned()
    } else {
        format!("Last open there, newest first: {}", open.join(" , "))
    }
}

/// What the agent hears when its run for `user` goes on in the server browser ([`last_open`]).
pub fn moved(waited: u64, tabs: &Value, user: &str) -> String {
    let minutes = if waited == 1 { "minute" } else { "minutes" };
    let open = last_open(tabs, user);
    format!("The person closed the app, and no page of it answered for {waited} {minutes}, so this call did nothing. Until your turn ends, your browser tools work in the server's browser instead. Go on there: open the exact address you need with browser_read navigate; do not use tab numbers or refs from before. What was typed into forms is not carried over, nor is a sign-in the person did not save; a saved sign-in, also one they saved in the app's browser, is used when you navigate there. When a result has `site_login` expired, or the page itself asks for a sign-in, tell the person which website needs it; `app_signed_in` is about this app only. If the outcome of an earlier step is unknown, look on the website first whether it happened, and never repeat it unchecked. Tell the person in one sentence that you go on in the server's browser because the app was closed. {open}")
}

/// What the agent is asked with the first result of a chat; `goes_on` when it may move to the server.
pub fn keep_open(minutes: u64, goes_on: bool) -> String {
    let wait = if minutes == 1 {
        "a minute".to_owned()
    } else {
        format!("{minutes} minutes")
    };
    let then = if goes_on {
        "you go on in the server's browser, where what was typed is missing, and so are sign-ins of the app's browser that the person did not save"
    } else {
        "you stop there"
    };
    format!("Tell the person now, once in this chat, in one short sentence of your own beside your next step: the browser works on their device, so they should keep the app, or the website this chat is on, open until you are done; if it is closed for more than {wait}, {then}. Do not wait for an answer.")
}

fn lately(worked: &Value, at: u64) -> bool {
    worked["at"]
        .as_u64()
        .is_some_and(|since| at <= since + WORKED_SECS)
}

/// Whether the call `call` nobody has taken may go at `at` to the page that asks with `asks`:
/// `{page, chats, visible}`, itself, the chats open in it and whether it is on screen. The page
/// that just worked for the chat goes first, since it has the tabs; then the one where the person
/// has the chat in front of them; every other one a little later. `seen` is what [`took`] noted.
pub fn offered_to(call: &Value, asks: &Value, seen: &Value, at: u64) -> bool {
    let waited = at.saturating_sub(call["created"].as_u64().unwrap_or(0));
    let session = call["session"].as_str().unwrap_or("");
    let worked = &seen["chats"][session];
    let after = if lately(worked, at) {
        if worked["page"] == asks["page"] {
            0
        } else {
            PREFERRED_SECS
        }
    } else if asks["chats"]
        .as_array()
        .is_some_and(|chats| chats.iter().any(|chat| chat == session))
    {
        if asks["visible"] == true {
            0
        } else {
            NEXT_SECS
        }
    } else if seen["page"] == asks["page"] {
        NEXT_SECS
    } else {
        PREFERRED_SECS
    };
    waited >= after
}

/// What the agent does with the link to a page: a link only shows it, `your_turn` gives the tab.
const LINK_NOTE: &str = "The page is open in the app on the person's device now. If the person wants the tab to do something in it themselves, or has to (sign in, type a code, pass a robot check), call browser_read your_turn with text before you reply: a link alone does not give it to them. If they only want to look, no your_turn: give them the newest page_link, unchanged, as a Markdown link; the page's own address opens outside the app.";
const YOURS_NOTE: &str = "The person has the tab. In your reply, say what to do there and give them this page_link, unchanged, as a Markdown link.";

/// Adds to the `output` of `action` the link that shows the person its page: the agent's Browser
/// page of this app at `origin`, with the tab of the chat `session` (web/pages/agent/browser/page-link.js
/// reads it). Reading, scrolling and closing follow another call, which gave the link already.
pub fn add_link(output: &mut Value, action: &str, origin: &str, agent: &str, session: &str) {
    if matches!(action, "read" | "scroll" | "close") || !output.is_object() {
        return;
    }
    let Ok(mut link) = url::Url::parse(origin).and_then(|origin| origin.join("/agent")) else {
        return;
    };
    if let Ok(mut path) = link.path_segments_mut() {
        path.push(agent).push("browser");
    }
    let web = output["url"]
        .as_str()
        .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
        .map(str::to_owned);
    if let Some(url) = &web {
        let mut query = link.query_pairs_mut();
        if let Some(tab) = output["tab"].as_u64() {
            query
                .append_pair("pageChat", session)
                .append_pair("pageTab", &tab.to_string());
        }
        query.append_pair("page", url);
    }
    output["page_link"] = json!(link.as_str());
    if web.is_some() {
        output["page_link_note"] = json!(if action == "your_turn" {
            YOURS_NOTE
        } else {
            LINK_NOTE
        });
    }
}

/// The most characters of the line that tells the person what to do.
const TURN_CHARS: usize = 200;

/// The action a call of the shared tool `tool` becomes, or why it cannot run there: the same
/// ones as in the person's own browser ([`own::extension_call`]), and `your_turn`, which gives
/// the tab to the person.
///
/// # Errors
/// The reason, for the agent.
pub fn action(tool: &str, args: &Value) -> Result<Value, String> {
    if tool == "browser_read" && args["action"] == "your_turn" {
        let text = args["text"].as_str().unwrap_or("").trim();
        if text.is_empty() {
            return Err(
                "your_turn needs text: one short line that tells the person what to do in the tab."
                    .into(),
            );
        }
        let line: String = text.chars().take(TURN_CHARS).collect();
        let mut call = json!({"action":"your_turn","text":line});
        if !args["tab"].is_null() {
            call["tab"] = args["tab"].clone();
        }
        return Ok(call);
    }
    // A wait touches no page: it needs none open, here or in the app.
    if tool == "browser_read" && args["action"] == "delay" {
        let ms = if args["ms"].is_null() {
            Some(300)
        } else {
            args["ms"].as_u64()
        };
        return ms
            .filter(|ms| (1..=10_000).contains(ms))
            .map(|ms| json!({"action":"delay","ms":ms}))
            .ok_or_else(|| "ms must be a whole number from 1 to 10000".into());
    }
    let mut call = own::extension_call(tool, args, true).map_err(|why| {
        why.replace("the person's own browser", "the browser inside the app")
            .replace("your own browser", "the browser inside the app")
            .replace("scroll, close;", "scroll, screenshot, delay, close;")
    })?;
    if call["action"] == "screenshot" {
        if let Some(name) = args["label"].as_str().and_then(crate::picture::name) {
            call["label"] = json!(name);
        }
    }
    Ok(call)
}

/// The websites an agent with Browser Control's `settings` may use there: its saved lists, and
/// the sites the person allowed for a while through `request_site` (`allowed`). `any`:
/// [`crate::unrestricted`].
pub fn sites(settings: &Value, app_hosts: &[String], allowed: Vec<String>, any: bool) -> OwnSites {
    let mut sites = own_sites(settings, app_hosts, any);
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
            ("browser_read", json!({"action":"script"})),
            ("browser_read", json!({"action":"allowed_sites"})),
            ("browser_read", json!({"action":"read","selector":"h1"})),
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
        assert!(action("browser_read", &json!({"action":"your_turn","text":" "})).is_err());
        let turn = json!({"action":"your_turn","text":"é".repeat(300),"tab":2,"url":"x"});
        assert_eq!(
            action("browser_read", &turn),
            Ok(json!({"action":"your_turn","text":"é".repeat(TURN_CHARS),"tab":2}))
        );
        let wait = |ms: Value| action("browser_read", &json!({"action":"delay","ms":ms}));
        assert_eq!(wait(json!(5000)), Ok(json!({"action":"delay","ms":5000})));
        assert_eq!(wait(Value::Null), Ok(json!({"action":"delay","ms":300})));
        assert!(wait(json!(10_001)).is_err() && wait(json!("soon")).is_err());
        let click = action("browser_input", &json!({"action":"click","ref":"[24]"})).unwrap();
        assert_eq!(click, json!({"action":"click","ref":24}));
    }

    #[test]
    fn a_picture_is_taken_here_with_the_agents_name_for_it() {
        let args = json!({"action":"screenshot","tab":2,"label":"Home / phone","offset":3});
        assert_eq!(
            action("browser_read", &args),
            Ok(json!({"action":"screenshot","tab":2,"label":"Home  phone"}))
        );
        assert_eq!(
            action("browser_read", &json!({"action":"screenshot","label":""})),
            Ok(json!({"action":"screenshot"}))
        );
        let why = action("browser_read", &json!({"action":"script"})).unwrap_err();
        assert!(why.contains("screenshot"), "{why}");
    }

    #[test]
    fn a_draft_check_shows_its_own_chat_beside_the_page() {
        for (url, shown) in [
            (
                "https://app.example/app?tab=builds",
                "https://app.example/app?tab=builds&session_id=s1",
            ),
            (
                "https://app.example/agent/helper/abilities",
                "https://app.example/agent/helper/abilities?session_id=s1",
            ),
            ("/app#/admin/builds", "/app?session_id=s1#/admin/builds"),
            ("/app?session_id=s2&tab=app", "/app?session_id=s2&tab=app"),
            ("/agent/helper/chat/s1", "/agent/helper/chat/s1"),
            ("/api/v3/status", "/api/v3/status"),
        ] {
            assert_eq!(beside_chat(url, "s1"), shown);
        }
    }

    #[test]
    fn only_allowed_websites_are_opened() {
        let app = ["app.example".to_owned()];
        let settings = json!({"allow_sites":"shop.example, app.example","block_sites":"admin.shop.example, bad.example"});
        let extra = ["news.example", "10.0.0.1", "bad.example", "shop.example"];
        let sites = sites(&settings, &app, extra.map(str::to_owned).to_vec(), false);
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
        // Unrestricted opens every public website, and still never those four.
        let any = super::sites(&settings, &app, vec![], true);
        let why = |url: &str| refusal(&json!({"action":"open","url":url}), &any, &app);
        assert_eq!(why("https://other.example"), None);
        for url in [
            "https://bad.example",
            "https://app.example/app",
            "http://127.0.0.1/",
            "file:///etc/passwd",
        ] {
            assert!(why(url).is_some(), "{url}");
        }
        assert!(refusal(&json!({"action":"read"}), &OwnSites::default(), &app).is_some());
    }

    #[test]
    fn the_page_with_the_chat_goes_first() {
        let call = json!({"created":100,"session":"s"});
        let asks = |page: &str, chats: &[&str], visible: bool| json!({"page":page,"chats":chats,"visible":visible});
        let first = |asks: &Value, seen: &Value| {
            (100..110)
                .find(|at| offered_to(&call, asks, seen, *at))
                .map(|at| at - 100)
        };
        let old = json!({"seen":99,"page":"a"});
        for (asks, seen, after) in [
            (asks("b", &["s"], true), &old, 0),
            (asks("b", &["s"], false), &old, 2),
            (asks("a", &["other"], true), &old, 2),
            (asks("b", &["other"], true), &old, 5),
            // A page of an earlier version says nothing about its chats.
            (json!({"page":"b"}), &old, 5),
            (json!({"page":"b"}), &Value::Null, 5),
        ] {
            assert_eq!(first(&asks, seen), Some(after), "{asks} {seen}");
        }
        let mut seen = old;
        took(&mut seen, "a", "s", 99);
        assert_eq!(
            first(&asks("a", &[], false), &seen),
            Some(0),
            "has the tabs"
        );
        assert_eq!(first(&asks("b", &["s"], true), &seen), Some(5));
        took(&mut seen, "b", "t", 99 + WORKED_SECS + 1);
        assert_eq!(seen["chats"].as_object().unwrap().len(), 1, "old ones go");
        assert_eq!(seen["page"], "b");
    }

    #[test]
    fn a_result_links_to_its_tab_in_the_app() {
        let link = |mut output: Value, action: &str| {
            add_link(&mut output, action, "https://app.example", "one", "c-1");
            output
        };
        let opened = link(
            json!({"tab":3,"url":"https://a.example/x?b=1&c=(2)"}),
            "open",
        );
        assert_eq!(opened["page_link"], "https://app.example/agent/one/browser?pageChat=c-1&pageTab=3&page=https%3A%2F%2Fa.example%2Fx%3Fb%3D1%26c%3D%282%29");
        assert_eq!(opened["page_link_note"], LINK_NOTE);
        let given = link(json!({"tab":3,"url":"https://a.example/"}), "your_turn");
        assert_eq!(given["page_link_note"], YOURS_NOTE);
        assert!(given["page_link"].is_string());
        for output in [
            json!({"tabs":[]}),
            json!({"tab":3,"url":"about:blank"}),
            json!({"tab":3,"url":"javascript:alert(1)"}),
        ] {
            let got = link(output, "tabs");
            assert_eq!(got["page_link"], "https://app.example/agent/one/browser");
            assert!(got["page_link_note"].is_null());
        }
        let read = json!({"tab":3,"url":"https://a.example/"});
        for action in ["read", "scroll", "close"] {
            assert_eq!(link(read.clone(), action), read);
        }
        assert_eq!(link(json!("text"), "open"), "text");
    }

    #[test]
    fn a_run_waits_once_for_a_closed_app() {
        for (set, minutes) in [
            (Value::Null, 2),
            (json!(0), 1),
            (json!(5), 5),
            (json!(99), 10),
        ] {
            assert_eq!(away_minutes(&json!({"app_wait_minutes":set})), minutes);
        }
        let chat = json!({"told":1,"missed":{"run":"r","until":220}});
        let seen = |at: u64| json!({"seen":at});
        assert!(still_away(&chat, &seen(100), "r") && still_away(&chat, &Value::Null, "r"));
        assert!(!still_away(&chat, &seen(100), "next"));
        assert!(!still_away(&chat, &seen(220), "r"), "the app is back");
        assert!(!still_away(&Value::Null, &seen(100), "r"));
        assert!(away(Some(2)).contains("for 2 minutes") && !away(None).contains("minute"));
    }

    #[test]
    fn a_run_that_moves_hears_the_addresses() {
        let mut chat = json!({"told":1});
        assert!(!note_address(
            &mut chat,
            "a",
            &json!({"url":"https://a.example/"})
        ));
        assert!(!note_address(
            &mut chat,
            "a",
            &json!({"tab":1,"url":"about:blank"})
        ));
        for tab in 1..=10 {
            let url = format!("https://a.example/{tab}");
            assert!(note_address(&mut chat, "a", &json!({"tab":tab,"url":url})));
            assert!(
                !note_address(&mut chat, "a", &json!({"tab":tab,"url":url})),
                "the same again"
            );
        }
        assert!(note_address(
            &mut chat,
            "a",
            &json!({"tab":5,"url":"https://a.example/new"})
        ));
        let tabs = chat["tabs"].as_array().unwrap();
        assert!(tabs.len() == KEPT_TABS && tabs.last().unwrap()["tab"] == 5);
        assert!(
            moved(2, &chat["tabs"], "a").contains("2 minutes, so")
                && moved(2, &chat["tabs"], "a")
                    .contains("first: https://a.example/new , https://a.example/10 ,")
        );
        assert!(moved(1, &Value::Null, "a").contains("No page was open."));
        // Another person's tab with the same number is another tab, and stays theirs.
        let theirs = json!({"tab":5,"url":"https://b.example/"});
        assert!(note_address(&mut chat, "b", &theirs));
        assert!(!moved(2, &chat["tabs"], "a").contains("b.example"));
        assert!(moved(2, &chat["tabs"], "b").contains("first: https://b.example/"));
        assert!(note_address(&mut chat, "a", &json!({"closed":5})));
        assert!(!note_address(&mut chat, "a", &json!({"closed":5})));
        assert!(!moved(2, &chat["tabs"], "a").contains("/new"));
        assert!(moved(2, &chat["tabs"], "b").contains("b.example"));
    }

    #[test]
    fn a_page_is_there_while_it_asks() {
        assert!(is_open(&json!({"seen":100}), 130) && !is_open(&json!({"seen":100}), 131));
        assert!(!is_open(&Value::Null, 0));
    }
}
