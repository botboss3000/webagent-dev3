//! Browser Control's shared tools in the person's own browser (docs/browser-extension.md,
//! "Browser Control in your own browser"): which pending call a tool call is, the browser it was
//! decided for, and the extension action each supported call becomes. An action the extension
//! has no counterpart for is refused with its reason; nothing falls back to the server browser.

use serde_json::{json, Map, Value};

/// The oldest extension whose action messages the shared tools rely on (0.10.0: `ref` targets,
/// `still_loading` reads, `open` results with the tab).
pub const SHARED_MIN: (u32, u32, u32) = (0, 10, 0);

/// The oldest extension that opens this app for a draft check, in a tab of its own with the
/// check's view-only sign-in (`draft.js`, 0.19.0).
pub const DRAFT_MIN: (u32, u32, u32) = (0, 19, 0);

/// Why an action failed in the extension (`failure` in `core.js`, since 0.21.0), in one fixed word for
/// the result's `error_kind`: the error's own text can quote a website and never reaches the issue
/// list. `extension_taken_over` and `extension_not_agreed` are the person's own choice.
const TROUBLES: [&str; 16] = [
    "extension_arguments",
    "extension_changed",
    "extension_draft",
    "extension_failed",
    "extension_no_picture",
    "extension_no_tab",
    "extension_not_agreed",
    "extension_not_appeared",
    "extension_not_loaded",
    "extension_not_started",
    "extension_refused",
    "extension_setting",
    "extension_site",
    "extension_taken_over",
    "extension_too_large",
    "extension_unknown",
];

/// The one of them an extension's answer names with `kind`; `extension_unknown` for anything else,
/// as from an older extension.
pub fn trouble(kind: &Value) -> &'static str {
    TROUBLES
        .into_iter()
        .find(|known| kind == known)
        .unwrap_or("extension_unknown")
}

/// Where the draft check in the own browser of `user` with `agent` is noted, as in
/// [`crate::page::draft`].
pub fn draft(user: &str, agent: &str) -> String {
    format!("browser_own_draft:{user}:{agent}")
}

/// Actions the server browser has no counterpart for: only the own browser lists and opens tabs.
pub const OWN_ONLY_READS: [&str; 2] = ["open", "tabs"];

/// The pending call `pending_id` of `run`: the run's own, or one of its batch.
pub fn pending<'a>(run: &'a Value, pending_id: &str) -> Option<&'a Value> {
    let batch = run["batch"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    std::iter::once(&run["pending"])
        .chain(batch.iter().map(|entry| &entry["pending"]))
        .find(|pending| !pending_id.is_empty() && pending["id"] == pending_id)
}

/// Whether `args` name a vault entry or one-time code anywhere (a field or a script step).
/// None is read or sent to the extension (vault fill in the own browser comes with B4).
pub fn names_vault(args: &Value) -> bool {
    match args {
        Value::Object(map) => map.iter().any(|(key, value)| {
            matches!(key.as_str(), "vault" | "totp" | "vault_entry") && !value.is_null()
                || names_vault(value)
        }),
        Value::Array(items) => items.iter().any(names_vault),
        _ => false,
    }
}

/// The extension action for a call of shared tool `tool` with `args` in the own browser, or the
/// reason it cannot run there. `picture`: whether a picture may be taken there, in the person's own
/// browser only while the agent checks its own draft.
pub fn extension_call(tool: &str, args: &Value, picture: bool) -> Result<Value, String> {
    let action = args["action"].as_str().unwrap_or("");
    if names_vault(args) {
        return Err("Vault entries are not typed in the person's own browser yet; the person can sign in there themselves.".into());
    }
    if !args["selector"].is_null() {
        if tool == "browser_read" {
            return Err("In the person's own browser a read takes no selector: leave it out. The text comes in parts with its headings and numbered controls; go on with offset set to next_offset.".into());
        }
        return Err("In the person's own browser, target an element by its ref from the last read, not a CSS selector.".into());
    }
    let keep: &[&str] = match (tool, action) {
        ("browser_read", "tabs") => &[],
        ("browser_read", "open" | "navigate") => &["url"],
        ("browser_read", "read") => &["offset"],
        ("browser_read", "scroll") => &["dy"],
        ("browser_read", "close") => &[],
        ("browser_read", "screenshot") if picture => &[],
        ("browser_input", "click") => &["ref"],
        ("browser_input", "type") => &["ref", "text", "clear", "submit"],
        ("browser_input", "press") => &["key", "ref"],
        ("browser_read", "allowed_sites") => {
            return Err("In the person's own browser, browser_status lists the sites it may open, refuses and blocks; nothing was done.".into());
        }
        ("browser_read", "your_turn") => return Err(NO_OWN_TURN.into()),
        ("browser_read" | "browser_input", _) => {
            return Err(format!(
                "{tool} {action} is not available in the person's own browser yet. There: browser_read tabs, open, navigate, read, scroll, close; browser_input click, type, press."
            ))
        }
        // The engine refuses it first (`access::browser_choice::OWN_SIGN_IN_REFUSAL`, same words).
        ("browser_sign_in", _) => {
            return Err("browser_sign_in is not available in your own browser yet; the person can sign in there themselves.".into());
        }
        _ => {
            return Err(format!(
                "{tool} is not available in the person's own browser yet."
            ))
        }
    };
    // The extension keys a read's refs by number (the extension's contract, core.js), so a
    // string ref such as "24" or "[24]" is sent as 24 and anything else is refused.
    // An empty ref is no ref, as models fill in empty fields (`server_args` does the same).
    let reference = match &args["ref"] {
        Value::Null => None,
        Value::String(text) if text.trim().is_empty() => None,
        value => Some(own_ref(value).ok_or_else(|| {
            "In the person's own browser, ref is the number from the last read, such as 24."
                .to_owned()
        })?),
    };
    if matches!(action, "click" | "type") && reference.is_none() {
        return Err(format!(
            "{action} in the person's own browser needs ref, from the last browser_read read."
        ));
    }
    if matches!(action, "open" | "navigate") && args["url"].as_str().is_none_or(str::is_empty) {
        return Err(format!("{action} needs url."));
    }
    let mut call = Map::new();
    call.insert("action".into(), json!(action));
    // ref is added below as the parsed number, or left out when absent.
    for key in keep.iter().chain(&["tab"]).filter(|key| **key != "ref") {
        if let Some(value) = args.get(*key).filter(|value| !value.is_null()) {
            call.insert((*key).into(), value.clone());
        }
    }
    if let (Some(number), true) = (reference, keep.contains(&"ref")) {
        call.insert("ref".into(), json!(number));
    }
    Ok(Value::Object(call))
}

/// A ref the model gave for the own browser as the extension's number: a whole number, or a
/// string of one, with or without the read's brackets.
fn own_ref(value: &Value) -> Option<u64> {
    match value {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => {
            let text = text.trim();
            let inner = text
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
                .unwrap_or(text);
            inner.parse().ok()
        }
        _ => None,
    }
}

/// Why the server browser refuses a call that only the own browser can run: listing or opening
/// tabs, or the own browser's `ref`, `tab`, `clear` and `submit` arguments.
pub fn server_refusal(tool: &str, args: &Value) -> Option<String> {
    server_args(tool, args).err()
}

/// Why an own-browser-only argument was refused on the server browser, with what to do there.
fn server_only_refusal(key: &str) -> String {
    match key {
        "clear" => "clear works only in the person's own browser; leave it out here: the server browser always adds to the field's text.".into(),
        "submit" => "submit works only in the person's own browser; here press Enter as its own step after typing.".into(),
        _ => format!("{key} works only in the person's own browser; in the server browser target elements with selector."),
    }
}

const NO_OWN_TURN: &str = "your_turn works only in the browser inside the app. Here, tell the person in the chat what to do in their browser; they take over by clicking the page and hand back with the button on it.";
const NO_SERVER_TURN: &str = "your_turn works only in the browser inside the app: nobody sits at the server browser. For a sign-in use browser_sign_in; otherwise tell the person in the chat what you could not do.";
pub const PREVIEW_ON_NAVIGATE: &str = "preview_task goes with navigate, as a call of its own; a script after it stays on that preview.";

/// `args` for the server browser: an own-browser-only argument left empty (`ref` "", `clear` or
/// `submit` false, any of them null) is removed, since models fill optional arguments and the
/// worker refuses names it does not know; a real one, or an own-browser-only action, is refused.
pub fn server_args(tool: &str, args: &Value) -> Result<Value, String> {
    let action = args["action"].as_str().unwrap_or("");
    if tool == "browser_read" && OWN_ONLY_READS.contains(&action) {
        return Err(format!("browser_read {action} works only in the person's own browser; in the server browser use navigate."));
    }
    if tool == "browser_read" && action == "your_turn" {
        return Err(NO_SERVER_TURN.into());
    }
    // Only the names these two tools added for the own browser; browser_sign_in keeps its own
    // `submit` selector and every other tool its arguments.
    let keys: &[&str] = match tool {
        "browser_read" => {
            // Only opening a page can show a task's preview.
            if !args["preview_task"].is_null() && action != "navigate" {
                if args["preview_task"] != "" {
                    return Err(PREVIEW_ON_NAVIGATE.into());
                }
                let mut args = args.clone();
                if let Some(map) = args.as_object_mut() {
                    map.remove("preview_task");
                }
                return server_args(tool, &args);
            }
            &["tab"]
        }
        "browser_input" => &["ref", "tab", "clear", "submit"],
        _ => return Ok(args.clone()),
    };
    let mut args = args.clone();
    for &key in keys {
        let empty = match &args[key] {
            Value::Null | Value::Bool(false) => true,
            Value::String(text) => key == "ref" && text.is_empty(),
            _ => false,
        };
        if !empty {
            return Err(server_only_refusal(key));
        }
        if let Some(map) = args.as_object_mut() {
            map.remove(key);
        }
    }
    Ok(args)
}

/// What a call says that the person's linked browser did not take although it is open.
pub const NOT_TAKEN: &str = "The person's browser is open, but its extension did not take this action, so nothing was done. If the browser was closed meanwhile, its earlier tabs are not yours any more: call tabs, or open the address again";

/// What the agent hears when the person's browser stayed away; `waited` minutes, or `None` when an
/// earlier call of its run did the waiting.
#[must_use]
pub fn away(waited: Option<u64>) -> String {
    let waited = match waited {
        Some(1) => " for 1 minute".to_owned(),
        Some(minutes) => format!(" for {minutes} minutes"),
        None => String::new(),
    };
    format!("The browser you use is the person's own, with the extension, and it did not answer{waited}: they closed it, their computer sleeps or the connection is lost. Nothing was done. Do not call the browser again now. First finish what needs no browser. Then end your turn: say what is done, what is left, that they should open their browser (Chrome or Firefox) again, and that you go on when they press Continue or send a message.")
}

/// What the agent hears when its run for `user` goes on in the server browser because the person's
/// own browser stayed away; `tabs` as in [`crate::page::moved`].
#[must_use]
pub fn moved(waited: u64, tabs: &Value, user: &str) -> String {
    let minutes = if waited == 1 { "minute" } else { "minutes" };
    let open = crate::page::last_open(tabs, user);
    format!("The person's own browser did not answer for {waited} {minutes}: they closed it, their computer sleeps or the connection is lost, so this call did nothing. Until your turn ends, your browser tools work in the server's browser instead. Go on there: open the exact address you need with browser_read navigate; do not use tab numbers or refs from before, and target elements with selector. What was typed into forms is not carried over, nor is a sign-in of their own browser: only one they saved for this app is used when you navigate there. When a result has `site_login` expired, or the page itself asks for a sign-in, tell the person which website needs it and do not try to go round it; `app_signed_in` is about this app only. If the outcome of an earlier step is unknown, look on the website first whether it happened, and never repeat it unchecked; if you cannot see it there, do not repeat it and say so. Tell the person in one sentence that you go on in the server's browser because theirs is not open. {open}")
}

/// Notes which browser answered the last call of `run`, and whether the person had taken it over
/// then ([`gone`]). `call` is the call's record: it says so also when what the call did is unknown.
#[must_use]
pub fn answered(run: &str, call: &Value) -> Value {
    json!({"run":run,"device":call["device"],"taken":call["kind"] == "extension_taken_over"})
}

/// Whether the browser `run` works in is away, so that the run may go on elsewhere. `before` and
/// `after` are the ids of the linked browsers when the wait began and now: one unlinked meanwhile
/// was taken back by the person, and so was the one that [`answered`] `last` when it is not linked
/// any more or the person had taken it over.
#[must_use]
pub fn gone(last: &Value, run: &str, before: &[&str], after: &[&str]) -> bool {
    let of_run = last["run"] == run;
    let taken_back =
        of_run && (last["taken"] == true || !after.iter().any(|device| last["device"] == **device));
    !before.is_empty() && !taken_back && before.iter().all(|device| after.contains(device))
}

/// What the agent is asked with the first result of a chat in the person's own browser; `goes_on`
/// when it may move to the server.
#[must_use]
pub fn keep_open(minutes: u64, goes_on: bool) -> String {
    let wait = if minutes == 1 {
        "a minute".to_owned()
    } else {
        format!("{minutes} minutes")
    };
    let then = if goes_on {
        "you go on in the server's browser, where what was typed is missing, and so are sign-ins they did not save for this app"
    } else {
        "you stop there"
    };
    format!("Tell the person now, once in this chat, in one short sentence of your own beside your next step: you work in their own browser, so they should keep it open until you are done; if it is closed for more than {wait}, {then}. Do not wait for an answer.")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words of the extension itself are all known here, and nothing else gets through.
    #[test]
    fn a_failure_in_the_extension_has_one_fixed_word() {
        for known in TROUBLES {
            assert_eq!(trouble(&json!(known)), known);
        }
        for other in [
            Value::Null,
            json!("page_site"),
            json!("https://a.test/?code=1"),
        ] {
            assert_eq!(trouble(&other), "extension_unknown");
        }
        let core = include_str!("../../../../web/browser-extension/core.js");
        let mut used = 0;
        for line in core.lines().filter_map(|line| line.split_once("failure(")) {
            let line = line.1;
            for (at, _) in line.match_indices(", '") {
                let Some((word, rest)) = line[at + 3..].split_once('\'') else {
                    continue;
                };
                if !word.is_empty()
                    && word.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
                    && (rest.starts_with(')') || rest.starts_with(", "))
                {
                    let word = format!("extension_{word}");
                    assert_eq!(trouble(&json!(word)), word, "{line}");
                    used += 1;
                }
            }
        }
        assert!(used > 20, "{used}");
    }

    #[test]
    fn a_browser_the_person_took_back_is_not_gone() {
        let none = Value::Null;
        assert!(gone(&none, "r", &["x"], &["x"]));
        assert!(!gone(&none, "r", &[], &[]), "none linked");
        assert!(!gone(&none, "r", &["x", "old"], &["old"]), "unlinked");
        let worked = answered("r", &json!({"device":"x"}));
        assert!(gone(&worked, "r", &["x", "old"], &["x", "old"]));
        assert!(!gone(&worked, "r", &["old"], &["old"]), "unlinked before");
        assert!(gone(&worked, "next", &["old"], &["old"]), "another run");
        let taken = answered(
            "r",
            &json!({"device":"x","started":true,"kind":"extension_taken_over"}),
        );
        assert!(!gone(&taken, "r", &["x"], &["x"]), "taken over");
    }

    #[test]
    fn a_task_preview_opens_only_with_navigate() {
        let navigate =
            json!({"action":"navigate","url":"https://a.test","preview_task":"task-one"});
        assert_eq!(server_args("browser_read", &navigate), Ok(navigate.clone()));
        let read = json!({"action":"read","preview_task":"task-one"});
        assert_eq!(
            server_args("browser_read", &read),
            Err(PREVIEW_ON_NAVIGATE.into())
        );
        assert_eq!(
            server_args("browser_read", &json!({"action":"read","preview_task":""})),
            Ok(json!({"action":"read"}))
        );
    }

    #[test]
    fn allowed_sites_in_the_own_browser_points_to_browser_status() {
        let why =
            extension_call("browser_read", &json!({"action": "allowed_sites"}), false).unwrap_err();
        assert!(why.contains("browser_status"), "{why}");
    }

    #[test]
    fn supported_calls_become_extension_actions_with_only_their_fields() {
        assert_eq!(
            extension_call(
                "browser_read",
                &json!({"action":"open","url":"https://a.test","tab":3,"timeout_ms":9}),
                false
            ),
            Ok(json!({"action":"open","url":"https://a.test","tab":3}))
        );
        assert_eq!(
            extension_call(
                "browser_input",
                &json!({"action":"type","ref":"4","text":"hi","submit":true}),
                false
            ),
            Ok(json!({"action":"type","ref":4,"text":"hi","submit":true}))
        );
        for given in [json!(24), json!("24"), json!("[24]"), json!(" 24 ")] {
            assert_eq!(
                extension_call(
                    "browser_input",
                    &json!({"action":"click","ref":given,"tab":7}),
                    false
                ),
                Ok(json!({"action":"click","ref":24,"tab":7})),
                "{given}"
            );
        }
        assert_eq!(
            extension_call(
                "browser_input",
                &json!({"action":"press","key":"Enter","ref":""}),
                false
            ),
            Ok(json!({"action":"press","key":"Enter"}))
        );
        for given in [json!("e4"), json!("2.5"), json!(-1), json!(""), json!(true)] {
            assert!(
                extension_call(
                    "browser_input",
                    &json!({"action":"click","ref":given}),
                    false
                )
                .is_err(),
                "{given}"
            );
        }
        assert_eq!(
            extension_call("browser_read", &json!({"action":"tabs"}), false),
            Ok(json!({"action":"tabs"}))
        );
        assert_eq!(
            extension_call(
                "browser_input",
                &json!({"action":"press","key":"Enter"}),
                false
            ),
            Ok(json!({"action":"press","key":"Enter"}))
        );
    }

    #[test]
    fn only_the_browser_inside_the_app_gives_control_to_the_person() {
        let args = json!({"action":"your_turn","text":"Sign in"});
        let own = extension_call("browser_read", &args, false).unwrap_err();
        let server = server_args("browser_read", &args).unwrap_err();
        for why in [own, server] {
            assert!(
                why.starts_with("your_turn works only in the browser inside the app"),
                "{why}"
            );
        }
    }

    #[test]
    fn a_picture_is_taken_only_while_a_draft_is_checked() {
        let args = json!({"action":"screenshot","tab":4});
        assert!(extension_call("browser_read", &args, false).is_err());
        assert_eq!(extension_call("browser_read", &args, true), Ok(args));
    }

    #[test]
    fn what_the_extension_lacks_is_refused_with_the_reason() {
        for (tool, args) in [
            ("browser_read", json!({"action":"screenshot"})),
            ("browser_input", json!({"action":"hover","ref":"e1"})),
            ("browser_input", json!({"action":"click","selector":"#go"})),
            ("browser_read", json!({"action":"read","selector":"h1"})),
            ("browser_input", json!({"action":"click"})),
            ("browser_read", json!({"action":"navigate"})),
            ("browser_test", json!({"action":"measure"})),
            ("browser_record", json!({"action":"start"})),
            ("browser_sign_in", json!({"action":"fill"})),
        ] {
            assert!(extension_call(tool, &args, false).is_err(), "{tool} {args}");
        }
    }

    #[test]
    fn the_server_browser_refuses_what_only_the_own_browser_has() {
        assert!(server_refusal("browser_read", &json!({"action":"tabs"})).is_some());
        assert!(server_refusal(
            "browser_read",
            &json!({"action":"open","url":"https://a.test"})
        )
        .is_some());
        assert!(server_refusal("browser_input", &json!({"action":"click","ref":"e1"})).is_some());
        assert!(server_refusal("browser_read", &json!({"action":"read","tab":2})).is_some());
        assert_eq!(
            server_refusal(
                "browser_read",
                &json!({"action":"navigate","url":"https://a.test"})
            ),
            None
        );
        assert_eq!(
            server_refusal("browser_input", &json!({"action":"click","selector":"#go"})),
            None
        );
    }

    #[test]
    fn other_tools_keep_their_own_arguments_on_the_server_browser() {
        let fill =
            json!({"action":"fill","fields":[{"selector":"#u","vault":"v"}],"submit":"#login"});
        assert_eq!(server_args("browser_sign_in", &fill), Ok(fill.clone()));
        let test = json!({"action":"screenshot","tab":1});
        assert_eq!(server_args("browser_test", &test), Ok(test.clone()));
    }

    #[test]
    fn empty_own_arguments_are_dropped_for_the_server_browser() {
        assert_eq!(
            server_args(
                "browser_input",
                &json!({"action":"click","selector":"#go","ref":"","submit":false,"clear":false,"tab":null})
            ),
            Ok(json!({"action":"click","selector":"#go"}))
        );
        for (key, value) in [
            ("ref", json!("e1")),
            ("tab", json!(2)),
            ("clear", json!(true)),
            ("submit", json!(true)),
        ] {
            let mut args = json!({"action":"type","selector":"#q","text":"x"});
            args[key] = value;
            let why = server_args("browser_input", &args).unwrap_err();
            assert!(why.starts_with(key), "{key}: {why}");
            if key == "clear" {
                assert!(why.contains("adds to the field"), "{why}");
            } else if key == "submit" {
                assert!(why.contains("press Enter"), "{why}");
            }
        }
    }

    #[test]
    fn vault_values_are_refused_before_anything_is_sent() {
        for args in [
            json!({"action":"type","ref":"e1","vault":"bank"}),
            json!({"action":"script","steps":[{"action":"type","vault":"bank"}]}),
            json!({"action":"type","ref":"e1","totp":"bank"}),
        ] {
            let why = extension_call("browser_input", &args, false).unwrap_err();
            assert!(why.contains("Vault"), "{why}");
        }
        assert!(!names_vault(&json!({"action":"type","text":"vault"})));
    }

    #[test]
    fn a_pending_call_is_found_in_the_run_or_its_batch() {
        let run = json!({"pending":{"id":"a","browser":"own"},
            "batch":[{"pending":{"id":"b","browser":"server"}}]});
        assert_eq!(pending(&run, "a").unwrap()["browser"], "own");
        assert_eq!(pending(&run, "b").unwrap()["browser"], "server");
        assert!(pending(&run, "").is_none());
        assert!(pending(&run, "c").is_none());
    }
}
