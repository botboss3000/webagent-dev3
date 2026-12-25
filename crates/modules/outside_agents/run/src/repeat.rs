//! The same call again. A client that lost an answer sends its call once more under a new
//! request id, so a repeat is known by the connection, the chat, the tool and the arguments.
use serde_json::{json, Value};
use webagent_engine::tools::retry_guard;
use webagent_host_core::digest;

/// How the earlier call ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum End {
    /// It still runs or waits for the person.
    Open,
    /// It has a result.
    Ran,
    /// Nobody knows whether it took effect.
    Unknown,
    /// It ended before its tool ran.
    NotRun,
}

/// The newest earlier call with the same arguments.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Earlier {
    pub end: End,
    /// When the outside agent was first given its end.
    pub handed_over_at: Option<i64>,
    /// It belongs to the burst that the new call would go on with.
    pub same_burst: bool,
}

/// What a repeated call gets.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Decision {
    /// The earlier call itself: its caller has not had the end of it.
    Attach,
    /// The stored result, and how to run it again on purpose.
    Stored,
    /// A run of its own. With `carry` the repeat guard knows the earlier call.
    New { carry: bool },
}

/// What happens to a call like `earlier` at `now`. `repeatable` calls have no effect to repeat;
/// `on_purpose` ones name an earlier call.
pub(crate) fn decide(
    earlier: &Earlier,
    repeatable: bool,
    on_purpose: bool,
    now: i64,
    resend_seconds: i64,
) -> Decision {
    let Some(handed_over) = earlier.handed_over_at.filter(|_| earlier.end != End::Open) else {
        return Decision::Attach;
    };
    if repeatable || earlier.end == End::NotRun {
        return Decision::New { carry: false };
    }
    if !on_purpose && earlier.end == End::Ran && now - handed_over < resend_seconds {
        return Decision::Stored;
    }
    Decision::New {
        carry: on_purpose || earlier.same_burst,
    }
}

/// The name of "the same call" of one connection in one chat. The arguments that mark a repeat
/// on purpose are left out.
pub(crate) fn call_key(connection: &str, chat: &str, tool: &str, args: &Value) -> String {
    digest(&json!([connection, chat, retry_guard::key(tool, args)]))
}

/// The repeat guard's entry about the earlier run `run` of the same call, for the new run.
pub(crate) fn carried(run: &Value, tool: &str, args: &Value, end: End) -> Option<Value> {
    let key = retry_guard::key(tool, args);
    let entry = match run["retry_guard"]["actions"].get(&key) {
        Some(entry) => entry.clone(),
        // The run stopped before the guard could note the call.
        None if end == End::Unknown => {
            json!({"call_id":run["calls"][0]["call_id"],"state":"uncertain","tool":tool})
        }
        None => return None,
    };
    let mut guard = json!({"actions":{},"decisions":[]});
    guard["actions"][key] = entry;
    Some(guard)
}

/// The id by which the repeat guard knows the call of the earlier run `run`.
pub(crate) fn repeat_id(run: &Value, tool: &str, args: &Value) -> String {
    let noted = &run["retry_guard"]["actions"][retry_guard::key(tool, args)]["call_id"];
    noted
        .as_str()
        .or_else(|| run["calls"][0]["call_id"].as_str())
        .unwrap_or_default()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RESEND: i64 = 60;

    fn earlier(end: End, handed_over_at: Option<i64>, same_burst: bool) -> Earlier {
        Earlier {
            end,
            handed_over_at,
            same_burst,
        }
    }

    #[test]
    fn a_call_whose_end_nobody_had_is_never_run_twice() {
        for repeatable in [false, true] {
            for on_purpose in [false, true] {
                let open = earlier(End::Open, None, true);
                assert_eq!(
                    decide(&open, repeatable, on_purpose, 9_999, RESEND),
                    Decision::Attach
                );
                for end in [End::Ran, End::Unknown, End::NotRun] {
                    let lost = earlier(end, None, false);
                    assert_eq!(
                        decide(&lost, repeatable, on_purpose, 9_999, RESEND),
                        Decision::Attach,
                        "{end:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_write_is_answered_from_store_at_first_and_guarded_afterwards() {
        let ran = earlier(End::Ran, Some(100), true);
        assert_eq!(decide(&ran, false, false, 159, RESEND), Decision::Stored);
        let guarded = Decision::New { carry: true };
        assert_eq!(decide(&ran, false, false, 160, RESEND), guarded);
        assert_eq!(decide(&ran, false, true, 101, RESEND), guarded);
        // Another burst is another turn of the conversation: the write is not a repeat there.
        let later = earlier(End::Ran, Some(100), false);
        let fresh = Decision::New { carry: false };
        assert_eq!(decide(&later, false, false, 160, RESEND), fresh);
        assert_eq!(decide(&later, false, true, 160, RESEND), guarded);
    }

    #[test]
    fn an_unknown_write_reaches_the_guard_and_a_read_just_runs() {
        let unknown = earlier(End::Unknown, Some(100), true);
        assert_eq!(
            decide(&unknown, false, false, 101, RESEND),
            Decision::New { carry: true }
        );
        for end in [End::Ran, End::Unknown] {
            assert_eq!(
                decide(&earlier(end, Some(100), true), true, false, 101, RESEND),
                Decision::New { carry: false }
            );
        }
        assert_eq!(
            decide(
                &earlier(End::NotRun, Some(100), true),
                false,
                false,
                101,
                RESEND
            ),
            Decision::New { carry: false }
        );
    }

    #[test]
    fn the_key_separates_connections_and_chats_and_ignores_the_repeat_marks() {
        let args = json!({"to":"a"});
        let key = call_key("c1", "s1", "send", &args);
        let marked = json!({"to":"a","_repeat_of":"oa_1","_repeat_reason":"why"});
        assert_eq!(key, call_key("c1", "s1", "send", &marked));
        assert_ne!(key, call_key("c2", "s1", "send", &args));
        assert_ne!(key, call_key("c1", "s2", "send", &args));
        assert_ne!(key, call_key("c1", "s1", "send", &json!({"to":"b"})));
    }

    #[test]
    fn the_guard_learns_of_the_earlier_call_only_when_there_is_something_to_learn() {
        let args = json!({"to":"a"});
        let key = retry_guard::key("send", &args);
        let mut run = json!({"calls":[{"call_id":"oa_1"}]});
        assert_eq!(carried(&run, "send", &args, End::Ran), None);
        assert_eq!(repeat_id(&run, "send", &args), "oa_1");
        let unknown = carried(&run, "send", &args, End::Unknown).unwrap();
        assert_eq!(unknown["actions"][&key]["state"], "uncertain");
        assert_eq!(unknown["actions"][&key]["call_id"], "oa_1");
        run["retry_guard"] =
            json!({"actions":{(key.clone()):{"call_id":"oa_0","state":"completed"}}});
        let known = carried(&run, "send", &args, End::Ran).unwrap();
        assert_eq!(known["actions"][&key]["state"], "completed");
        assert_eq!(repeat_id(&run, "send", &args), "oa_0");
    }
}
