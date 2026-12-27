//! Browser Control's tool split (browser merge, release B1): which tool owns each server-browser
//! action, and how a call of a split-out tool reaches the worker, which still knows only
//! `browser_read` and `browser_input`.
//!
//! - `browser_test` owns the page-testing actions (sizes, keyboard, dark mode, measuring,
//!   colours, timing, DOM changes, animations, previews). A development tool, off by default.
//! - `browser_sign_in` owns vault typing and saving a sign-in; it always asks by default.
//!
//! A script step must be allowed by the tool that owns its action: a step owned by another tool
//! runs when that tool would run now without asking, or when it asks and a person approved
//! this script call, never when it is off (checked by the host), and sign-in
//! steps never run inside a script.
use serde_json::{json, Map, Value};

/// The page-testing tool.
pub const TEST: &str = "browser_test";
/// The sign-in tool.
pub const SIGN_IN: &str = "browser_sign_in";
/// The reading tool.
pub const READ: &str = "browser_read";
/// The input tool.
pub const INPUT: &str = "browser_input";
/// The recording tool, which the worker runs as it is.
pub const RECORD: &str = "browser_record";

/// Actions that moved from `browser_read` to `browser_test`.
pub const TEST_ACTIONS: &[&str] = &[
    "preview",
    "screen_size",
    "keyboard",
    "display_preferences",
    "measure",
    "pixels",
    "performance",
    "mutations",
    "animations",
];
/// `browser_read`'s own actions.
pub const READ_ACTIONS: &[&str] = &[
    "allowed_sites",
    "navigate",
    "read",
    "wait_for",
    "delay",
    "scroll",
    "screenshot",
    "close",
];
/// `browser_input`'s own actions.
pub const INPUT_ACTIONS: &[&str] = &["click", "type", "press", "touch", "wheel", "pinch", "hover"];
/// `browser_sign_in`'s actions.
pub const SIGN_IN_ACTIONS: &[&str] = &["fill", "save_login"];
/// Most fields one `fill` call types.
pub const FILL_FIELDS_MAX: usize = 6;

/// The tool that owns a step or call `step`: sign-in when it types a vault entry or saves a
/// sign-in, else by its action. `None` for an unknown action.
pub fn owner(step: &Value) -> Option<&'static str> {
    let action = step["action"].as_str().unwrap_or("");
    if action == "save_login"
        || action == "fill"
        || !step["vault"].is_null()
        || !step["totp"].is_null()
    {
        return Some(SIGN_IN);
    }
    if TEST_ACTIONS.contains(&action) {
        Some(TEST)
    } else if READ_ACTIONS.contains(&action) {
        Some(READ)
    } else if INPUT_ACTIONS.contains(&action) {
        Some(INPUT)
    } else {
        None
    }
}

/// The tool to use instead, for a call of `name` whose action (or vault field) another tool now
/// owns; `None` when `name` may make the call. Argument checking against the tool's schema
/// usually refuses such a call first (the moved actions left the schemas), with the tool's
/// `usage_hint` naming the new tool; this is the host's own guard behind it.
pub fn moved(name: &str, args: &Value) -> Option<String> {
    if args["action"] == "script" {
        return None;
    }
    let owner = owner(args)?;
    (owner != name).then(|| {
        let action = args["action"].as_str().unwrap_or("");
        let what = if owner == SIGN_IN && action != "save_login" {
            "typing a vault entry".to_owned()
        } else {
            action.to_owned()
        };
        format!("{what} is now part of {owner}, not {name}: call {owner} instead")
    })
}

/// Why a script of `name` may not run as written, or the tools other than `name` whose
/// permission its steps need. Sign-in steps never run in a script; `browser_test` and
/// `browser_read` scripts hold no input steps.
pub fn script_owners(name: &str, args: &Value) -> Result<Vec<&'static str>, String> {
    let steps = args["steps"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let mut others = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        let Some(owner) = owner(step) else {
            continue; // The worker names an unknown action itself.
        };
        if owner == SIGN_IN {
            return Err(format!(
                "step {index}: sign-in steps cannot run in a script; call {SIGN_IN} fill, which types several fields and submits with one approval"
            ));
        }
        if owner == INPUT && name != INPUT {
            return Err(format!(
                "step {index}: {} is an input step; input scripts belong to {INPUT}",
                step["action"].as_str().unwrap_or("")
            ));
        }
        if owner != name && !others.contains(&owner) {
            others.push(owner);
        }
    }
    Ok(others)
}

/// Whether a script step owned by another tool may run, given that tool's permission now
/// (`off`, `ask` or `auto`) and whether a person approved this script call itself (its card,
/// or a current saved approval). Off always refuses, also after an approval.
pub fn step_allowed(permission: &str, call_approved: bool) -> bool {
    match permission {
        "auto" => true,
        "ask" => call_approved,
        _ => false,
    }
}

/// Whether a person approved the call `pending_id` of `run` (its card, or a current saved
/// approval): the run's own pending call or the parallel batch entry with that id. Browser
/// tools never run as background work (`background_capable` false), so there is nothing else
/// to look in; anything not found counts as not approved.
pub fn call_approved(run: &Value, pending_id: &str) -> bool {
    let batch = run["batch"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    std::iter::once(&run["pending"])
        .chain(batch.iter().map(|entry| &entry["pending"]))
        .find(|pending| !pending_id.is_empty() && pending["id"] == pending_id)
        .is_some_and(|pending| {
            pending["human_approved"] == true || !pending["saved_approval"].is_null()
        })
}

/// The worker call for a call of `name`: the worker's tool and arguments. `browser_test` runs
/// as `browser_read`; `browser_sign_in fill` runs as one `browser_input` script typing each
/// field and, with `submit`, clicking it.
pub fn worker_call(name: &str, args: &Value) -> Result<(&'static str, Value), String> {
    match name {
        TEST => {
            let action = args["action"].as_str().unwrap_or("");
            if action != "script" && !TEST_ACTIONS.contains(&action) {
                return Err(format!(
                    "{TEST} actions: {}, script",
                    TEST_ACTIONS.join(", ")
                ));
            }
            Ok((READ, args.clone()))
        }
        SIGN_IN => match args["action"].as_str().unwrap_or("") {
            "save_login" => {
                let mut call = Map::new();
                call.insert("action".into(), json!("save_login"));
                if let Some(origin) = args.get("origin") {
                    call.insert("origin".into(), origin.clone());
                }
                Ok((INPUT, Value::Object(call)))
            }
            "fill" => Ok((INPUT, fill_script(args)?)),
            _ => Err(format!("{SIGN_IN} actions: fill, save_login")),
        },
        READ => Ok((READ, args.clone())),
        INPUT => Ok((INPUT, args.clone())),
        RECORD => Ok((RECORD, args.clone())),
        _ => Err(format!("{name} is not a server browser tool")),
    }
}

/// `fill`'s fields as one input script: a `type` step per field, then a click on `submit`.
fn fill_script(args: &Value) -> Result<Value, String> {
    let fields = args["fields"]
        .as_array()
        .filter(|fields| (1..=FILL_FIELDS_MAX).contains(&fields.len()))
        .ok_or_else(|| format!("fill needs 1 to {FILL_FIELDS_MAX} fields"))?;
    let mut steps = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        let selector = field["selector"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("field {index} needs a selector"))?;
        let vault = field["vault"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("field {index} needs a vault entry name"))?;
        let mut step = json!({"action":"type","selector":selector,"vault":vault});
        if field["totp"] == true {
            step["totp"] = json!(true);
        }
        steps.push(step);
    }
    if let Some(submit) = args["submit"].as_str().filter(|s| !s.is_empty()) {
        steps.push(json!({"action":"click","selector":submit}));
    }
    Ok(json!({"action":"script","steps":steps}))
}

/// The vault entry names a worker call types: its own field and its script steps'.
pub fn vault_names(args: &Value) -> Vec<String> {
    let steps = args["steps"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    std::iter::once(args)
        .chain(steps)
        .filter_map(|step| step["vault"].as_str())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_server_tool_reaches_the_worker() {
        for name in crate::SERVER_TOOLS {
            let args = match *name {
                SIGN_IN => json!({"action":"save_login","origin":"https://a.example"}),
                TEST => json!({"action":"measure"}),
                RECORD => json!({"action":"status"}),
                _ => json!({"action":"read"}),
            };
            let (worker, _) = worker_call(name, &args).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!([READ, INPUT, RECORD].contains(&worker), "{name}");
        }
    }

    #[test]
    fn every_action_has_one_owner() {
        for (tool, actions) in [
            (TEST, TEST_ACTIONS),
            (READ, READ_ACTIONS),
            (INPUT, INPUT_ACTIONS),
            (SIGN_IN, SIGN_IN_ACTIONS),
        ] {
            for action in actions {
                assert_eq!(owner(&json!({ "action": action })), Some(tool), "{action}");
            }
        }
        assert_eq!(
            owner(&json!({"action":"type","vault":"site"})),
            Some(SIGN_IN)
        );
        assert_eq!(owner(&json!({"action":"nope"})), None);
    }

    #[test]
    fn moved_actions_name_their_new_tool() {
        let why = moved(READ, &json!({"action":"measure"})).unwrap();
        assert!(why.contains("browser_test"), "{why}");
        let why = moved(INPUT, &json!({"action":"type","selector":"#p","vault":"x"})).unwrap();
        assert!(why.contains("browser_sign_in"), "{why}");
        assert!(moved(INPUT, &json!({"action":"save_login"})).is_some());
        assert!(moved(READ, &json!({"action":"read"})).is_none());
        assert!(moved(TEST, &json!({"action":"measure"})).is_none());
        assert!(moved(INPUT, &json!({"action":"type","text":"hi"})).is_none());
    }

    #[test]
    fn script_steps_need_their_owning_tool() {
        let mixed = json!({"action":"script","steps":[
            {"action":"navigate"},{"action":"screen_size","preset":"phone"}]});
        assert_eq!(script_owners(READ, &mixed).unwrap(), vec![TEST]);
        assert_eq!(script_owners(TEST, &mixed).unwrap(), vec![READ]);
        let input = json!({"action":"script","steps":[{"action":"click","selector":"a"}]});
        assert!(script_owners(TEST, &input).is_err());
        assert!(script_owners(READ, &input).is_err());
        assert!(script_owners(INPUT, &input).unwrap().is_empty());
        let vault = json!({"action":"script","steps":[{"action":"type","vault":"x"}]});
        assert!(script_owners(INPUT, &vault)
            .unwrap_err()
            .contains("browser_sign_in"));
        let save = json!({"action":"script","steps":[{"action":"save_login"}]});
        assert!(script_owners(INPUT, &save).is_err());
    }

    #[test]
    fn a_step_follows_its_owners_permission() {
        // Operator (read runs), member (read asks) approved and not approved, and Off.
        assert!(step_allowed("auto", false));
        assert!(step_allowed("ask", true));
        assert!(!step_allowed("ask", false));
        assert!(!step_allowed("off", true));
        assert!(!step_allowed("off", false));
    }

    #[test]
    fn only_this_calls_own_approval_counts() {
        let run = json!({"pending":{"id":"p0","human_approved":false},"batch":[
            {"pending":{"id":"p1","human_approved":true}},
            {"pending":{"id":"p2","human_approved":false}},
            {"pending":{"id":"p3","saved_approval":"s1"}}]});
        assert!(call_approved(&run, "p1"), "approved in the batch");
        assert!(
            !call_approved(&run, "p2"),
            "another batch call was approved, not this one"
        );
        assert!(call_approved(&run, "p3"), "saved approval");
        assert!(!call_approved(&run, "p0"));
        assert!(!call_approved(&run, "missing"));
        assert!(!call_approved(&run, ""));
        let single = json!({"pending":{"id":"p9","human_approved":true}});
        assert!(call_approved(&single, "p9"));
    }

    #[test]
    fn fill_types_every_field_then_submits() {
        let (tool, call) = worker_call(
            SIGN_IN,
            &json!({"action":"fill","fields":[
            {"selector":"#user","vault":"shop"},{"selector":"#pass","vault":"shop"},
            {"selector":"#code","vault":"shop-otp","totp":true}],"submit":"#go"}),
        )
        .unwrap();
        assert_eq!(tool, INPUT);
        assert_eq!(call["action"], "script");
        let steps = call["steps"].as_array().unwrap();
        assert_eq!(steps.len(), 4);
        assert_eq!(steps[2]["totp"], true);
        assert_eq!(steps[3], json!({"action":"click","selector":"#go"}));
        assert_eq!(vault_names(&call), vec!["shop", "shop", "shop-otp"]);
        assert!(worker_call(SIGN_IN, &json!({"action":"fill","fields":[]})).is_err());
        assert!(worker_call(
            SIGN_IN,
            &json!({"action":"fill","fields":[{"selector":"#a"}]})
        )
        .is_err());
    }

    #[test]
    fn test_runs_as_read_and_refuses_other_actions() {
        let (tool, call) = worker_call(TEST, &json!({"action":"measure","selector":"a"})).unwrap();
        assert_eq!((tool, call["action"].as_str()), (READ, Some("measure")));
        assert!(worker_call(TEST, &json!({"action":"click"})).is_err());
        assert!(worker_call(TEST, &json!({"action":"script","steps":[]})).is_ok());
        let (tool, call) = worker_call(
            SIGN_IN,
            &json!({"action":"save_login","origin":"https://a.example"}),
        )
        .unwrap();
        assert_eq!(
            (tool, call["origin"].as_str()),
            (INPUT, Some("https://a.example"))
        );
    }
}
