//! Which browser a Browser Control call drives, and the permission it is decided by
//! (docs/roadmap/browser-control-merge.md, "Which browser a chat uses").
//!
//! An agent's `browser_control` setting `browser` is `server`, `own`, `page` or `both`. `page` is the
//! browser inside the app, on the person's own device (docs/browser-page.md): its calls are decided
//! as `page_browser_read`, ... and always take the stricter of the server browser's permission and
//! [`own_ceiling`]; no level has a permission of its own for it. `page_server` is the same until the
//! person closes the app: then the chat's record ([`away_record`]) makes it the server browser for the
//! rest of that run (docs/browser-page-away.md), decided by the server browser's permission. `own_server` is
//! `own` with the same move when the person's own browser is gone. Under `both`
//! the chat's own record (`browser_control_chat:<sid>`) picks one; with no record the browser
//! is unknown and a call is decided by the stricter of the two browsers' permissions. A shared
//! tool decided for the own browser is decided under its own name (`own_browser_read`, ...), and
//! a saved approval keeps the browser it was given for, so one browser's never counts for the
//! other.
//!
//! Every shared-tool call records the browser it was decided for (`pending.browser`, [`label`]);
//! the action runs only in that browser, and only while the chat still uses it. A call is never
//! decided, asked about or run while the browser is unknown ([`UNKNOWN_REFUSAL`]). An own-browser
//! permission the owner set (`own_browser_read`, ...) stands by itself; until then the own browser
//! takes the stricter of the server browser's permission and [`own_ceiling`]. No saved approval is
//! saved or used while the browser is unknown.

use crate::Permission;
use serde_json::Value;

/// The ability whose setting chooses the browser.
pub const ABILITY: &str = "browser_control";
/// Where a chat's own choice is stored, followed by the session id.
pub const CHAT_RECORD: &str = "browser_control_chat:";
/// Where a chat's record of the browser on the person's side is kept (`webagent_browser::page::chat`),
/// followed by the session id. It can hold addresses.
pub const PLACE_RECORD: &str = "browser_page_chat:";

/// The documents about the browsers of the chat `sid`, which go with it when it is deleted for good.
pub fn chat_documents(sid: &str) -> [String; 2] {
    [CHAT_RECORD, PLACE_RECORD].map(|prefix| format!("{prefix}{sid}"))
}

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
    /// The browser inside the app, on the person's own device (the agent's Browser page).
    Page,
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
        "page" => Browser::Page,
        PAGE_SERVER | OWN_SERVER if moved_away(&visibility[VISIBILITY_KEY]) => Browser::Server,
        PAGE_SERVER => Browser::Page,
        OWN_SERVER => Browser::Own,
        // Left by a move under another setting: no choice made under this one.
        "both" if away_or_back(&visibility[VISIBILITY_KEY]) => Browser::Unknown,
        "both" => match visibility[VISIBILITY_KEY]["browser"].as_str() {
            Some("server") => Browser::Server,
            Some("own") => Browser::Own,
            _ => Browser::Unknown,
        },
        _ => Browser::Server,
    }
}

/// The browser a tool list is offered for: the one the setting names, and the server under `both`.
/// It never reads the chat's record, so the offered tools do not change during a chat; under
/// `both` a tool the server browser has is listed and each call is decided for its browser.
pub fn listing(visibility: &Value) -> Browser {
    match visibility["settings"][ABILITY]["browser"].as_str() {
        Some("own" | OWN_SERVER) => Browser::Own,
        Some("page" | PAGE_SERVER) => Browser::Page,
        _ => Browser::Server,
    }
}

/// The setting for the browser inside the app that goes on in the server browser once the person
/// closed the app.
pub const PAGE_SERVER: &str = "page_server";

/// Whether the agent works in the browser inside the app, also when it may move from there.
pub fn on_page(settings: &Value) -> bool {
    matches!(settings["browser"].as_str(), Some("page" | PAGE_SERVER))
}

/// Whether the agent goes on in the server browser when the app is closed.
pub fn may_move(visibility: &Value) -> bool {
    visibility["settings"][ABILITY]["browser"] == PAGE_SERVER
}

/// The setting for the person's own browser that goes on in the server browser once it is gone.
pub const OWN_SERVER: &str = "own_server";

/// Whether the agent goes on in the server browser when the person's own browser is gone.
pub fn own_may_move(visibility: &Value) -> bool {
    visibility["settings"][ABILITY]["browser"] == OWN_SERVER
}

/// The browser on the person's side that a run may leave for the server browser under the agent's
/// setting, and that a person brings it back to; `None` when runs never move.
pub fn home(visibility: &Value) -> Option<Browser> {
    if may_move(visibility) {
        Some(Browser::Page)
    } else if own_may_move(visibility) {
        Some(Browser::Own)
    } else {
        None
    }
}

/// Whether the chat's record decides the browser.
pub fn reads_chat_record(visibility: &Value) -> bool {
    home(visibility).is_some() || visibility["settings"][ABILITY]["browser"] == "both"
}

/// The chat record of `run`, which goes on in the server browser since the browser on the person's
/// side is gone. It counts while that run goes on ([`away_run`]): the next one starts at [`home`] again.
pub fn away_record(run: &str, at: u64) -> Value {
    serde_json::json!({"browser":"server","set_by":"away","run":run,"at":at})
}

/// Whether the chat record `record` moved its run in the very step `step` (its `model_turn`): the
/// other calls of that step were written for the browser it left.
pub fn moved_in(record: &Value, step: &Value) -> bool {
    !step.is_null() && record["step"] == *step
}

/// The run a chat record was made for when it moved.
pub fn away_run(record: &Value) -> Option<&str> {
    record["run"].as_str().filter(|_| moved_away(record))
}

/// Whether the chat record `record` is why the chat uses its browser now, so that who chose it and
/// the reason may be given. A move is while its run goes on there, not once that run ended or was
/// brought back; a choice is under `both` only. Neither is after the setting changed.
pub fn tells(visibility: &Value, record: &Value) -> bool {
    let now = effective(visibility);
    if home(visibility).is_some() {
        moved_away(record) && now == Browser::Server
    } else {
        reads_chat_record(visibility) && !away_or_back(record) && record["browser"] == label(now)
    }
}

/// Whether `record` lets `run` work in the server browser once it moved: only the run it
/// was made for.
pub fn went(record: &Value, run: &str) -> bool {
    away_run(record) == Some(run)
}

/// The chat record once the person brought `run` back to `home`: its next call there hears so
/// first ([`back_text`]).
pub fn back_record(run: &str, home: Browser, at: u64) -> Value {
    serde_json::json!({"browser":label(home),"set_by":"back","run":run,"at":at})
}

/// Whether `record` still has to tell `run` that it was brought back.
pub fn came_back(record: &Value, run: &str) -> bool {
    record["set_by"] == "back" && record["run"] == run
}

/// What the first call of a run hears after the person brought it back to `home`.
pub fn back_text(home: Browser) -> &'static str {
    if home == Browser::Own {
        OWN_BACK
    } else {
        BACK
    }
}

pub const OWN_BACK: &str = "The person brought this task to their own browser again, so this call did nothing and your browser tools work there from now on. If that browser was closed, its earlier tabs are not yours any more, and what you did in the server's browser does not show there. Call browser_read tabs, open the address you need again, and look on the website what is already done before you repeat anything.";
pub const BACK: &str = "The person is back and brought this task to the app's browser again, so this call did nothing and your browser tools work there from now on. The tabs there are as they were before: what you did in the server's browser does not show in them. Call browser_read tabs, open the address you need again, and look on the website what is already done before you repeat anything.";

fn moved_away(record: &Value) -> bool {
    record["set_by"] == "away"
}

fn away_or_back(record: &Value) -> bool {
    moved_away(record) || record["set_by"] == "back"
}

/// The name a pending call records for the browser it was decided for.
pub fn label(browser: Browser) -> &'static str {
    match browser {
        Browser::Server => "server",
        Browser::Own => "own",
        Browser::Page => "page",
        Browser::Unknown => "unknown",
    }
}

/// Whether a pending call decided for `recorded` (its `label`, absent for a call decided
/// before calls recorded one, which was the server browser) may run in `now`: only in the same
/// browser, so an approval given for one browser never runs in the other.
/// An unknown browser never matches, not even an unknown one.
pub fn same_browser(tool: &str, recorded: Option<&str>, now: Browser) -> bool {
    own_name(tool).is_none()
        || (now != Browser::Unknown && recorded.unwrap_or("server") == label(now))
}

/// The browser a pending call was decided for, when it is exactly `server`, `own` or `page`. A call
/// pending from before calls recorded one (no `browser` at all) was decided for the server.
/// Anything else (`unknown`, a wrong value) is `None` and never runs.
pub fn recorded(pending: &Value) -> Option<Browser> {
    match pending.get("browser") {
        None | Some(Value::Null) => Some(Browser::Server),
        Some(value) => match value.as_str() {
            Some("server") => Some(Browser::Server),
            Some("own") => Some(Browser::Own),
            Some("page") => Some(Browser::Page),
            _ => None,
        },
    }
}

/// What a shared-tool call gets while the chat has no browser yet (`both` with no choice).
pub const UNKNOWN_REFUSAL: &str = "This chat has no browser chosen yet, so nothing was done. Call browser_status with action use, browser server or own, and your reason; or tell the person they can switch the browser in the chat.";

/// What `browser_sign_in` gets in the own browser until vault fill there is built (B4).
pub const OWN_SIGN_IN_REFUSAL: &str = "browser_sign_in is not available in your own browser yet; the person can sign in there themselves.";

/// What `browser_sign_in` gets in the browser inside the app.
pub const PAGE_SIGN_IN_REFUSAL: &str = "browser_sign_in is not available in the browser inside the app; give the person the tab with browser_read your_turn, and they sign in there themselves.";

/// The permission names of the own browser, one per shared tool.
pub fn own_names() -> impl Iterator<Item = String> {
    SHARED_TOOLS.iter().filter_map(|tool| own_name(tool))
}

/// The most an owner may set an own-browser permission to: sign-in stays off until vault fill
/// in the own browser exists (B4, then at most Ask); the rest have no cap.
pub fn own_level_cap(own: &str) -> Permission {
    if own == "own_browser_sign_in" {
        Permission::Off
    } else {
        Permission::Auto
    }
}

/// What a call gets when the chat's browser changed after the call was decided.
pub const CHANGED_REFUSAL: &str = "The chat's browser changed after this call was decided, so nothing was done; call the tool again, and open the address there first if the page is not open.";

/// Record on `pending` the browser `now` a shared-tool call is decided for, the first time it is
/// decided. A call decided before keeps its browser: when the chat's browser changed since, the
/// call must not run ([`CHANGED_REFUSAL`]), so an approval given for one browser never carries
/// over to the other. A call already decided before calls recorded one (no `browser`, but a
/// decision or approval) counts as decided for the server browser.
pub fn record(tool: &str, pending: &mut Value, now: Browser) -> Result<(), &'static str> {
    if own_name(tool).is_none() {
        return Ok(());
    }
    let decided_before = !pending["decision"].is_null() || pending["human_approved"] == true;
    match pending.get("browser").filter(|value| !value.is_null()) {
        Some(_) => {
            if same_browser(tool, pending["browser"].as_str(), now) || now == Browser::Unknown {
                Ok(())
            } else {
                Err(CHANGED_REFUSAL)
            }
        }
        None if decided_before && now != Browser::Server => Err(CHANGED_REFUSAL),
        None => {
            pending["browser"] = Value::from(label(now));
            Ok(())
        }
    }
}

/// The chat record for the agent's `browser_status use` with `browser` and `reason`, given the
/// agent's `setting` and the chat's current `record`: only under `both`, and never over the
/// person's own choice ([`person_chose`]); `Err` says why nothing was changed.
pub fn agent_choice(
    setting: &str,
    record: Option<&Value>,
    browser: Option<&str>,
    reason: &str,
    at: u64,
) -> Result<Value, String> {
    if setting != "both" {
        return Err(format!("use works only when this agent can use both browsers; it uses the {setting} browser, which its owner chooses in Browser Control's settings."));
    }
    let Some(browser) = browser.filter(|b| matches!(*b, "server" | "own")) else {
        return Err("use needs browser: server or own.".into());
    };
    let reason = reason.trim();
    if reason.is_empty() || reason.len() > 300 {
        return Err(
            "use needs reason: one sentence (at most 300 characters) the person sees.".into(),
        );
    }
    if let Some(record) = record.filter(|record| person_chose(record)) {
        return Err(format!("The person chose the {} browser for this chat, so only they can change it (or choose \"let the agent choose\" in the chat).", record["browser"].as_str().unwrap_or("server")));
    }
    Ok(serde_json::json!({"browser":browser,"set_by":"agent","reason":reason,"at":at}))
}

/// Who a call runs for, as far as the own browser cares.
#[derive(Clone, Copy, Debug, Default)]
pub struct Caller {
    /// A person with an account is in the chat (not a visitor without one).
    pub signed_in: bool,
    /// The person's own chat run, not an automation, webhook, agent message or outside agent.
    pub attended: bool,
}

/// The tool that shows and, under `both`, switches the chat's browser.
pub const STATUS_TOOL: &str = "browser_status";

/// Why `browser_status` must not run, with nothing done: only the person's own chat run, with
/// an account, sees their extension or switches their chat's browser. `None` when it may.
pub fn status_refusal(caller: Caller) -> Option<&'static str> {
    if !caller.signed_in {
        Some("browser_status works only for people signed in with an account; nothing was done.")
    } else if !caller.attended {
        Some("browser_status is not used in automations, webhooks, agent messages or by outside agents; nothing was done.")
    } else {
        None
    }
}

/// Why a call of `tool` decided for `browser` must not run at all, with nothing done; `None`
/// when it may go on to its permission. `both` is whether the agent's setting is `both`, and
/// `permission` the call's decision: under `both` a listed tool that is off for the own
/// browser says so by name.
pub fn call_refusal(
    tool: &str,
    browser: Browser,
    both: bool,
    permission: Permission,
    caller: Caller,
) -> Option<String> {
    own_name(tool)?;
    match browser {
        Browser::Server => None,
        Browser::Unknown => Some(UNKNOWN_REFUSAL.into()),
        Browser::Own if !caller.signed_in => Some(
            "The person's own browser is used only for people signed in with an account; nothing was done.".into(),
        ),
        Browser::Own if !caller.attended => Some(
            "The person's own browser is not used in automations, webhooks, agent messages or by outside agents yet; nothing was done.".into(),
        ),
        Browser::Own if tool == "browser_sign_in" => Some(OWN_SIGN_IN_REFUSAL.into()),
        Browser::Own if both && permission == Permission::Off => Some(format!(
            "{tool} is off for the person's own browser in this agent; nothing was done."
        )),
        Browser::Own => None,
        Browser::Page if !caller.attended => Some(
            "The browser inside the app runs on the device of the person in the chat, so it is not used in automations, webhooks, agent messages or by outside agents; nothing was done.".into(),
        ),
        Browser::Page if tool == "browser_sign_in" => Some(PAGE_SIGN_IN_REFUSAL.into()),
        Browser::Page => None,
    }
}

/// Who set a chat's browser record: the person's own choice outranks the agent's.
pub fn person_chose(record: &Value) -> bool {
    record["set_by"] == "person"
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

/// The most an own-browser tool may have until its owner sets its own permission:
/// reading runs, typing asks, signing in and the developer tools are off.
pub fn own_ceiling(tool: &str) -> Permission {
    match tool {
        "browser_read" => Permission::Auto,
        "browser_input" => Permission::Ask,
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

/// The permission for `tool` given the server browser's decision `server` and, when the owner
/// set one, the own browser's own decision `own_set` (already through the tier, role and ability
/// gates): unchanged on the server browser; on the own browser `own_set`, else `server` capped by
/// [`own_ceiling`], never above [`own_level_cap`]; the stricter of both when the browser is not
/// known yet. The browser inside the app has no permission of its own: `server` capped by
/// [`own_ceiling`], whatever the own browser's is.
pub fn decide(
    tool: &str,
    browser: Browser,
    server: Permission,
    own_set: Option<Permission>,
) -> Permission {
    let Some(own_key) = own_name(tool) else {
        return server;
    };
    let own = stricter(
        own_set.unwrap_or_else(|| stricter(server, own_ceiling(tool))),
        own_level_cap(&own_key),
    );
    match browser {
        Browser::Server => server,
        Browser::Own => own,
        Browser::Page => stricter(server, own_ceiling(tool)),
        Browser::Unknown => stricter(server, own),
    }
}

/// The name a saved approval of `tool` is decided under for `browser`; `None` while the
/// browser is unknown, when none is saved or used. The saved entry records the browser, so an
/// approval in one browser never matches the other (`saved_approvals::matches`).
pub fn approval_name(tool: &str, browser: Browser) -> Option<String> {
    match (own_name(tool), browser) {
        (None, _) | (Some(_), Browser::Server) => Some(tool.to_owned()),
        (Some(own), Browser::Own) => Some(own),
        (Some(_), Browser::Page) => Some(format!("page_{tool}")),
        (Some(_), Browser::Unknown) => None,
    }
}

/// The shared tool behind a name [`approval_name`] gave for a browser other than the server's,
/// with that browser's label: `own_browser_read` is `("own", "browser_read")`. `None` for every
/// other name.
pub fn named_browser(name: &str) -> Option<(&'static str, &str)> {
    let (label, tool) = match name.strip_prefix("own_") {
        Some(tool) => ("own", tool),
        None => ("page", name.strip_prefix("page_")?),
    };
    SHARED_TOOLS.contains(&tool).then_some((label, tool))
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
        assert_eq!(listing(&with(Some("own"), None)), Browser::Own);
        for chat in [None, Some("server"), Some("own")] {
            assert_eq!(effective(&with(Some("page"), chat)), Browser::Page);
            assert_eq!(listing(&with(Some("page"), chat)), Browser::Page);
        }
        // The chat's own choice stays between the server and the extension.
        assert_eq!(
            effective(&with(Some("both"), Some("page"))),
            Browser::Unknown
        );
        assert_eq!(listing(&with(Some("both"), Some("own"))), Browser::Server);
        assert_eq!(listing(&with(None, None)), Browser::Server);
        assert!(!reads_chat_record(&with(Some("own"), None)));
        assert!(!reads_chat_record(&with(None, None)));
    }

    #[test]
    fn a_reason_is_given_only_while_it_applies() {
        let choice = |browser: &str, by: &str| json!({"browser":browser,"set_by":by,"reason":"x"});
        let records = [
            choice("server", "agent"),
            choice("own", "person"),
            away_record("r", 5),
            back_record("r", Browser::Own, 6),
            back_record("r", Browser::Page, 6),
            Value::Null,
        ];
        for setting in ["server", "own", "page", "both", PAGE_SERVER, OWN_SERVER] {
            for record in &records {
                let mut v = with(Some(setting), None);
                decorate(&mut v, Some(record.clone()));
                let by = record["set_by"].as_str();
                let applies = match setting {
                    "both" => matches!(by, Some("agent" | "person")),
                    PAGE_SERVER | OWN_SERVER => by == Some("away"),
                    _ => false,
                };
                assert_eq!(tells(&v, record), applies, "{setting}: {record}");
                // A record that is no longer read, as once the run that moved has ended.
                let ended = with(Some(setting), None);
                assert!(!tells(&ended, record), "{setting}, ended: {record}");
            }
        }
    }

    #[test]
    fn a_run_whose_app_was_closed_has_the_server_browser() {
        let moved = |setting: &str| {
            let mut v = with(Some(setting), None);
            let record = away_record("r", 5);
            assert!(!tells(&v, &record), "{setting}: the run that moved ended");
            decorate(&mut v, Some(record.clone()));
            let moves = [PAGE_SERVER, OWN_SERVER].contains(&setting);
            assert_eq!(tells(&v, &record), moves, "{setting}");
            effective(&v)
        };
        assert_eq!(moved(PAGE_SERVER), Browser::Server);
        assert_eq!(moved("page"), Browser::Page);
        assert_eq!(moved("own"), Browser::Own);
        assert_eq!(moved(OWN_SERVER), Browser::Server);
        assert_eq!(moved("both"), Browser::Unknown, "a changed setting");
        for chat in [None, Some("server"), Some("own")] {
            let v = with(Some(PAGE_SERVER), chat);
            assert_eq!((effective(&v), listing(&v)), (Browser::Page, Browser::Page));
            assert!(reads_chat_record(&v) && may_move(&v) && on_page(&v["settings"][ABILITY]));
        }
        for chat in [None, Some("server"), Some("page")] {
            let v = with(Some(OWN_SERVER), chat);
            assert_eq!((effective(&v), listing(&v)), (Browser::Own, Browser::Own));
            assert!(reads_chat_record(&v) && !may_move(&v) && !on_page(&v["settings"][ABILITY]));
            assert_eq!(home(&v), Some(Browser::Own));
        }
        assert_eq!(home(&with(Some(PAGE_SERVER), None)), Some(Browser::Page));
        for setting in ["server", "own", "both", "page"] {
            assert_eq!(
                home(&with(Some(setting), None)),
                None,
                "{setting} never moves"
            );
        }
        assert!(!may_move(&with(Some("page"), None)));
        assert_eq!(away_run(&away_record("r", 5)), Some("r"));
        assert_eq!(
            away_run(&json!({"browser":"server","set_by":"person","run":"r"})),
            None
        );
        assert!(!person_chose(&away_record("r", 5)));
        assert!(went(&away_record("r", 5), "r") && !went(&away_record("r", 5), "s"));
        let mut step = away_record("r", 5);
        assert!(!moved_in(&step, &json!(null)) && !moved_in(&step, &json!(2)));
        step["step"] = json!(2);
        assert!(moved_in(&step, &json!(2)) && !moved_in(&step, &json!(3)));
        let back = back_record("r", Browser::Page, 6);
        assert!(came_back(&back, "r") && !came_back(&back, "s") && !went(&back, "r"));
        let mut v = with(Some(PAGE_SERVER), None);
        decorate(&mut v, Some(back));
        assert_eq!(effective(&v), Browser::Page);
        for (setting, browser) in [(OWN_SERVER, Browser::Own), ("both", Browser::Unknown)] {
            let mut v = with(Some(setting), None);
            decorate(&mut v, Some(back_record("r", Browser::Own, 6)));
            assert_eq!(effective(&v), browser, "{setting}");
        }
        assert!(back_text(Browser::Own).contains("their own browser"));
        assert_eq!(back_text(Browser::Page), BACK);
    }

    #[test]
    fn the_server_browser_keeps_every_decision() {
        for tool in SHARED_TOOLS.iter().chain(&["request_site", "file_read"]) {
            for p in [Off, Ask, Auto] {
                assert_eq!(decide(tool, Browser::Server, p, Some(Off)), p, "{tool}");
            }
        }
    }

    #[test]
    fn browser_status_runs_only_in_the_persons_own_chat_run() {
        let caller = |signed_in, attended| Caller {
            signed_in,
            attended,
        };
        assert!(status_refusal(caller(true, true)).is_none());
        assert!(status_refusal(caller(false, true)).is_some());
        assert!(status_refusal(caller(true, false)).is_some());
    }

    #[test]
    fn the_own_browser_is_never_looser_than_the_server() {
        assert_eq!(decide("browser_read", Browser::Own, Auto, None), Auto);
        assert_eq!(decide("browser_input", Browser::Own, Auto, None), Ask);
        assert_eq!(decide("browser_sign_in", Browser::Own, Auto, None), Off);
        assert_eq!(decide("browser_test", Browser::Own, Auto, None), Off);
        assert_eq!(decide("browser_record", Browser::Own, Auto, None), Off);
        assert_eq!(decide("browser_read", Browser::Own, Off, None), Off);
        for tool in SHARED_TOOLS {
            for p in [Off, Ask, Auto] {
                for set in [None, Some(Off), Some(Ask), Some(Auto)] {
                    assert_eq!(
                        decide(tool, Browser::Unknown, p, set),
                        stricter(decide(tool, Browser::Own, p, set), p)
                    );
                }
            }
        }
        assert_eq!(decide("request_site", Browser::Own, Auto, None), Auto);
    }

    #[test]
    fn the_browser_inside_the_app_is_decided_as_itself() {
        for tool in SHARED_TOOLS {
            for p in [Off, Ask, Auto] {
                for set in [None, Some(Auto)] {
                    assert_eq!(
                        decide(tool, Browser::Page, p, set),
                        stricter(p, own_ceiling(tool)),
                        "{tool}"
                    );
                }
            }
        }
        let person = Caller {
            signed_in: true,
            attended: true,
        };
        let refused =
            |tool, caller| call_refusal(tool, Browser::Page, false, Auto, caller).is_some();
        assert!(!refused("browser_read", person) && !refused("browser_input", person));
        assert!(refused("browser_sign_in", person));
        // A visitor's own device runs it too; where it may go is the sites' check.
        let visitor = Caller {
            signed_in: false,
            ..person
        };
        assert!(!refused("browser_read", visitor) && refused("browser_sign_in", visitor));
        for signed_in in [true, false] {
            let nobody = Caller {
                signed_in,
                attended: false,
            };
            assert!(refused("browser_read", nobody));
        }
        // A call decided for one browser never runs in another.
        let mut call = json!({});
        record("browser_read", &mut call, Browser::Page).unwrap();
        assert_eq!(recorded(&call), Some(Browser::Page));
        for other in [Browser::Server, Browser::Own] {
            assert!(record("browser_read", &mut call, other).is_err());
        }
        let named = |browser| approval_name("browser_input", browser).unwrap();
        assert_eq!(
            named_browser(&named(Browser::Page)),
            Some(("page", "browser_input"))
        );
        assert_eq!(
            named_browser(&named(Browser::Own)),
            Some(("own", "browser_input"))
        );
        for name in ["browser_input", "page_file_read", "own_weekly_report"] {
            assert_eq!(named_browser(name), None);
        }
    }

    #[test]
    fn an_own_level_the_owner_set_stands_by_itself_but_sign_in_stays_off() {
        // Set, it is the own browser's permission, also above or below the server's.
        assert_eq!(decide("browser_input", Browser::Own, Ask, Some(Auto)), Auto);
        assert_eq!(decide("browser_test", Browser::Own, Off, Some(Auto)), Auto);
        assert_eq!(decide("browser_read", Browser::Own, Auto, Some(Off)), Off);
        assert_eq!(decide("browser_input", Browser::Own, Auto, Some(Ask)), Ask);
        // Sign-in in the own browser cannot be raised in this release.
        assert_eq!(
            decide("browser_sign_in", Browser::Own, Auto, Some(Auto)),
            Off
        );
        assert_eq!(own_level_cap("own_browser_sign_in"), Off);
        assert_eq!(own_level_cap("own_browser_input"), Auto);
    }

    #[test]
    fn calls_that_may_not_run_are_refused_before_their_permission() {
        let person = Caller {
            signed_in: true,
            attended: true,
        };
        assert_eq!(
            call_refusal("file_read", Browser::Unknown, true, Auto, person),
            None
        );
        assert_eq!(
            call_refusal("browser_read", Browser::Server, true, Auto, person),
            None
        );
        assert_eq!(
            call_refusal("browser_read", Browser::Unknown, true, Auto, person).as_deref(),
            Some(UNKNOWN_REFUSAL)
        );
        assert_eq!(
            call_refusal("browser_read", Browser::Own, true, Auto, person),
            None
        );
        let visitor = Caller {
            signed_in: false,
            attended: true,
        };
        assert!(
            call_refusal("browser_read", Browser::Own, false, Auto, visitor)
                .unwrap()
                .contains("signed in")
        );
        let automation = Caller {
            signed_in: true,
            attended: false,
        };
        assert!(
            call_refusal("browser_read", Browser::Own, false, Auto, automation)
                .unwrap()
                .contains("automations")
        );
        // The server browser stays as it was for both.
        assert_eq!(
            call_refusal("browser_read", Browser::Server, false, Auto, automation),
            None
        );
        assert_eq!(
            call_refusal("browser_sign_in", Browser::Own, false, Ask, person).as_deref(),
            Some(OWN_SIGN_IN_REFUSAL)
        );
        assert!(
            call_refusal("browser_test", Browser::Own, true, Off, person)
                .unwrap()
                .contains("browser_test is off for the person's own browser")
        );
        assert_eq!(
            call_refusal("browser_test", Browser::Own, false, Off, person),
            None
        );
    }

    #[test]
    fn a_call_keeps_the_browser_it_was_first_decided_for() {
        let mut pending = json!({"id":"p"});
        assert_eq!(record("browser_read", &mut pending, Browser::Own), Ok(()));
        assert_eq!(pending["browser"], "own");
        assert_eq!(record("browser_read", &mut pending, Browser::Own), Ok(()));
        // The chat switched while the card waited: never run, never re-recorded.
        assert_eq!(
            record("browser_read", &mut pending, Browser::Server),
            Err(CHANGED_REFUSAL)
        );
        assert_eq!(pending["browser"], "own");
        // A call from before this release that was already decided counts as the server's.
        let mut old = json!({"id":"q","decision":"allow"});
        assert_eq!(
            record("browser_input", &mut old, Browser::Own),
            Err(CHANGED_REFUSAL)
        );
        let mut old = json!({"id":"q","human_approved":true});
        assert_eq!(record("browser_input", &mut old, Browser::Server), Ok(()));
        assert_eq!(old["browser"], "server");
        // Other tools record nothing.
        let mut other = json!({});
        assert_eq!(record("file_read", &mut other, Browser::Own), Ok(()));
        assert!(other.get("browser").is_none());
    }

    #[test]
    fn the_persons_choice_outranks_the_agents_use() {
        let ok = agent_choice("both", None, Some("own"), "needs your sign-in", 5).unwrap();
        assert_eq!(
            ok,
            json!({"browser":"own","set_by":"agent","reason":"needs your sign-in","at":5})
        );
        // The agent may change its own choice.
        assert!(agent_choice("both", Some(&ok), Some("server"), "public page", 6).is_ok());
        let person = json!({"browser":"server","set_by":"person"});
        let why = agent_choice("both", Some(&person), Some("own"), "x", 7).unwrap_err();
        assert!(why.contains("The person chose the server browser"), "{why}");
        assert!(agent_choice("own", None, Some("own"), "x", 7).is_err());
        assert!(agent_choice("server", None, Some("own"), "x", 7).is_err());
        assert!(agent_choice("both", None, Some("unknown"), "x", 7).is_err());
        assert!(agent_choice("both", None, Some("own"), "  ", 7).is_err());
    }

    #[test]
    fn only_an_exact_browser_record_runs() {
        assert_eq!(recorded(&json!({})), Some(Browser::Server));
        assert_eq!(recorded(&json!({"browser":null})), Some(Browser::Server));
        assert_eq!(
            recorded(&json!({"browser":"server"})),
            Some(Browser::Server)
        );
        assert_eq!(recorded(&json!({"browser":"own"})), Some(Browser::Own));
        assert_eq!(recorded(&json!({"browser":"unknown"})), None);
        assert_eq!(recorded(&json!({"browser":"Own"})), None);
        assert_eq!(recorded(&json!({"browser":1})), None);
        assert!(person_chose(&json!({"browser":"own","set_by":"person"})));
        assert!(!person_chose(&json!({"browser":"own","set_by":"agent"})));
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
    fn a_call_runs_only_in_the_browser_it_was_decided_for() {
        assert!(same_browser("browser_input", Some("own"), Browser::Own));
        assert!(!same_browser("browser_input", Some("server"), Browser::Own));
        assert!(!same_browser("browser_input", Some("own"), Browser::Server));
        assert!(!same_browser(
            "browser_input",
            Some("unknown"),
            Browser::Own
        ));
        assert!(same_browser("browser_input", None, Browser::Server));
        assert!(!same_browser("browser_input", None, Browser::Own));
        // Unknown never matches unknown.
        assert!(!same_browser(
            "browser_input",
            Some("unknown"),
            Browser::Unknown
        ));
        assert!(!same_browser("browser_input", None, Browser::Unknown));
        assert!(same_browser("file_write", Some("own"), Browser::Server));
    }

    #[test]
    fn stricter_orders_off_ask_auto() {
        assert_eq!(stricter(Auto, Ask), Ask);
        assert_eq!(stricter(Ask, Off), Off);
        assert_eq!(stricter(Auto, Auto), Auto);
    }
}
