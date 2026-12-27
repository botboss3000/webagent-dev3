//! Which browser a Browser Control call drives, and the permission it is decided by
//! (docs/roadmap/browser-control-merge.md, "Which browser a chat uses").
//!
//! An agent's `browser_control` setting `browser` is `server`, `own` or `both`. Under `both`
//! the chat's own record (`browser_control_chat:<sid>`) picks one; with no record the browser
//! is unknown and a call is decided by the stricter of the two browsers' permissions. A shared
//! tool decided for the own browser is decided under its own name (`own_browser_read`, ...), so
//! once B2b adds own-browser permissions and per-browser saved approvals, one browser's never
//! counts for the other.
//!
//! Since B2a only the server browser exists. The setting itself is planned (B2b); a missing
//! setting means the server browser, so every call keeps its own name and nothing is decided
//! differently yet. Keeping saved approvals apart per browser is planned too (B2b); today none
//! is saved or used while the browser is unknown.

use crate::Permission;
use serde_json::Value;

/// The ability whose setting chooses the browser.
pub const ABILITY: &str = "browser_control";
/// Where a chat's own choice is stored, followed by the session id.
pub const CHAT_RECORD: &str = "browser_control_chat:";
/// Where [`decorate`] puts the chat's record in a visibility value; never a saved setting.
pub const VISIBILITY_KEY: &str = "_browser_control_chat";

/// The Browser Control tools that drive whichever browser the chat uses.
pub const SHARED_TOOLS: [&str; 5] = [
    "browser_read",
    "browser_input",
    "browser_sign_in",
    "browser_test",
    "browser_record",
];

/// The browser a call drives.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Browser {
    Server,
    Own,
    /// `both` with no choice made in the chat yet.
    Unknown,
}

/// The browser the chat uses: the agent's setting, and under `both` the chat's record.
/// An absent or unreadable setting is `server`, as it was before the setting existed.
pub fn effective(visibility: &Value) -> Browser {
    let setting = visibility["settings"][ABILITY]["browser"]
        .as_str()
        .unwrap_or("server");
    match setting {
        "own" => Browser::Own,
        "both" => match visibility[VISIBILITY_KEY]["browser"].as_str() {
            Some("server") => Browser::Server,
            Some("own") => Browser::Own,
            _ => Browser::Unknown,
        },
        _ => Browser::Server,
    }
}

/// Whether the chat's record decides the browser: only under the `both` setting.
pub fn reads_chat_record(visibility: &Value) -> bool {
    visibility["settings"][ABILITY]["browser"] == "both"
}

/// Copy the chat's browser record (as stored, or `None`) into `visibility`, where
/// [`effective`] reads it.
pub fn decorate(visibility: &mut Value, record: Option<Value>) {
    if let (Some(map), Some(record)) = (visibility.as_object_mut(), record) {
        map.insert(VISIBILITY_KEY.into(), record);
    }
}

/// The permission name `tool` is decided under on the own browser; `None` for a tool that
/// does not drive a browser (the server browser always keeps the tool's own name).
pub fn own_name(tool: &str) -> Option<String> {
    SHARED_TOOLS.contains(&tool).then(|| format!("own_{tool}"))
}

/// The most an own-browser tool may have until its owner sets its own permission (B2b):
/// reading runs, typing and signing in ask, the developer tools are off.
pub fn own_ceiling(tool: &str) -> Permission {
    match tool {
        "browser_read" => Permission::Auto,
        "browser_input" | "browser_sign_in" => Permission::Ask,
        _ => Permission::Off,
    }
}

/// The stricter of two permissions: Off before Ask before Auto.
pub fn stricter(a: Permission, b: Permission) -> Permission {
    fn rank(p: Permission) -> u8 {
        match p {
            Permission::Off => 0,
            Permission::Ask => 1,
            Permission::Auto => 2,
        }
    }
    if rank(a) <= rank(b) {
        a
    } else {
        b
    }
}

/// The permission for `tool` given the server browser's decision `server`: unchanged on the
/// server browser, capped by [`own_ceiling`] on the own browser, and the stricter of both when
/// the browser is not known yet.
pub fn decide(tool: &str, browser: Browser, server: Permission) -> Permission {
    if own_name(tool).is_none() {
        return server;
    }
    let own = stricter(server, own_ceiling(tool));
    match browser {
        Browser::Server => server,
        Browser::Own => own,
        Browser::Unknown => stricter(server, own),
    }
}

/// The name a saved approval of `tool` is decided under for `browser`; `None` while the
/// browser is unknown, when none is saved or used. Storing this name in the saved entry, so an
/// approval in one browser never matches the other, is planned (B2b).
pub fn approval_name(tool: &str, browser: Browser) -> Option<String> {
    match (own_name(tool), browser) {
        (None, _) | (Some(_), Browser::Server) => Some(tool.to_owned()),
        (Some(own), Browser::Own) => Some(own),
        (Some(_), Browser::Unknown) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use Permission::*;

    fn with(setting: Option<&str>, chat: Option<&str>) -> Value {
        let mut v = json!({"settings":{"browser_control":{}}});
        if let Some(s) = setting {
            v["settings"]["browser_control"]["browser"] = json!(s);
        }
        decorate(&mut v, chat.map(|c| json!({"browser":c})));
        v
    }

    #[test]
    fn setting_and_chat_choose_the_browser() {
        assert_eq!(effective(&with(None, None)), Browser::Server);
        assert_eq!(
            effective(&with(Some("server"), Some("own"))),
            Browser::Server
        );
        assert_eq!(effective(&with(Some("own"), Some("server"))), Browser::Own);
        assert_eq!(effective(&with(Some("both"), Some("own"))), Browser::Own);
        assert_eq!(
            effective(&with(Some("both"), Some("server"))),
            Browser::Server
        );
        assert_eq!(effective(&with(Some("both"), None)), Browser::Unknown);
        assert_eq!(
            effective(&with(Some("both"), Some("other"))),
            Browser::Unknown
        );
        assert_eq!(effective(&with(Some("nonsense"), None)), Browser::Server);
        assert_eq!(effective(&json!(null)), Browser::Server);
        assert!(reads_chat_record(&with(Some("both"), None)));
        assert!(!reads_chat_record(&with(Some("own"), None)));
        assert!(!reads_chat_record(&with(None, None)));
    }

    #[test]
    fn the_server_browser_keeps_every_decision() {
        for tool in SHARED_TOOLS.iter().chain(&["request_site", "file_read"]) {
            for p in [Off, Ask, Auto] {
                assert_eq!(decide(tool, Browser::Server, p), p, "{tool}");
            }
        }
    }

    #[test]
    fn the_own_browser_is_never_looser_than_the_server() {
        assert_eq!(decide("browser_read", Browser::Own, Auto), Auto);
        assert_eq!(decide("browser_input", Browser::Own, Auto), Ask);
        assert_eq!(decide("browser_sign_in", Browser::Own, Auto), Ask);
        assert_eq!(decide("browser_test", Browser::Own, Auto), Off);
        assert_eq!(decide("browser_record", Browser::Own, Auto), Off);
        assert_eq!(decide("browser_read", Browser::Own, Off), Off);
        for tool in SHARED_TOOLS {
            for p in [Off, Ask, Auto] {
                assert_eq!(
                    decide(tool, Browser::Unknown, p),
                    stricter(decide(tool, Browser::Own, p), p)
                );
            }
        }
        assert_eq!(decide("request_site", Browser::Own, Auto), Auto);
    }

    #[test]
    fn approvals_are_kept_per_browser() {
        assert_eq!(
            approval_name("browser_input", Browser::Server).as_deref(),
            Some("browser_input")
        );
        assert_eq!(
            approval_name("browser_input", Browser::Own).as_deref(),
            Some("own_browser_input")
        );
        assert_eq!(approval_name("browser_input", Browser::Unknown), None);
        assert_eq!(
            approval_name("file_read", Browser::Unknown).as_deref(),
            Some("file_read")
        );
    }

    #[test]
    fn stricter_orders_off_ask_auto() {
        assert_eq!(stricter(Auto, Ask), Ask);
        assert_eq!(stricter(Ask, Off), Off);
        assert_eq!(stricter(Auto, Auto), Auto);
    }
}
