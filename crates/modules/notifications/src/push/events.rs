//! Which saved runs become a notification (`docs/push-notifications.md`, "Which events"): a
//! pure map from a run record to at most one push event, its key and its one recipient. Kept
//! apart from [`crate::staging::run_notice`], which also wakes parent agents and keys its events
//! for the run's whole life.
use serde_json::Value;

/// The kinds of push event. Each saved run gives at most one; a request for staff gives one to
/// each staff member.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// An approval card is open (one per card).
    Approval,
    /// An action may or may not have run: the person must check it.
    Decision,
    /// The run failed, stopped or paused.
    Stopped,
    /// The run waits for a usage limit (grouped, without sound).
    Limited,
    /// The run continued by itself after a usage limit (grouped, without sound).
    Resumed,
    /// The run completed: the sender decides whether it is a question, a failure to do it,
    /// a finished run or a reminder, or nothing.
    Completed,
    /// Somebody in a chat asks for a person of the agent's team; no run gives it.
    Help,
    /// A model is not working (one outage notice; recovery never sends one).
    ModelProblem,
    /// A message between a user and the administrators.
    Message,
    /// An entry of the Notifications page the person asked to be reminded of.
    Reminder,
}

/// Every kind, in the order of [`Kind::as_str`].
pub const KINDS: [Kind; 10] = [
    Kind::Approval,
    Kind::Decision,
    Kind::Stopped,
    Kind::Limited,
    Kind::Resumed,
    Kind::Completed,
    Kind::Help,
    Kind::ModelProblem,
    Kind::Message,
    Kind::Reminder,
];

impl Kind {
    /// The staging type (`push.*`): such rows never reach the event list.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approval => "push.approval",
            Self::Decision => "push.decision",
            Self::Stopped => "push.stopped",
            Self::Limited => "push.limited",
            Self::Resumed => "push.resumed",
            Self::Completed => "push.completed",
            Self::Help => "push.help",
            Self::ModelProblem => "push.model",
            Self::Message => "push.message",
            Self::Reminder => "push.reminder",
        }
    }

    /// The kind of a staging type, `None` for anything that is not a push event.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        KINDS.into_iter().find(|kind| kind.as_str() == text)
    }

    /// Approvals, decisions and requests for staff: "Needs you".
    #[must_use]
    pub fn needs_you(self) -> bool {
        matches!(self, Self::Approval | Self::Decision | Self::Help)
    }

    /// Seconds a job of this kind may wait for its device: Needs you and messages a day, continued half an
    /// hour, a request for staff as long as it is open (at most the 28 days push services keep a
    /// message), everything else four hours.
    #[must_use]
    pub fn lifetime(self) -> i64 {
        match self {
            Self::Approval | Self::Decision | Self::Message => 24 * 3600,
            Self::Resumed => 30 * 60,
            Self::Help => 28 * 86_400,
            Self::Stopped
            | Self::Limited
            | Self::Completed
            | Self::ModelProblem
            | Self::Reminder => 4 * 3600,
        }
    }
}

/// A push event of one saved run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub kind: Kind,
    /// Deduplication key: one notification per key (`run:{id}:push:…`).
    pub key: String,
    /// The one person who gets it.
    pub person: String,
}

/// The daily usage limit's pause reason starts with this (`daily_refusal` in webagent-access).
const DAILY_LIMIT: &str = "Daily usage limit reached";

fn text<'a>(run: &'a Value, field: &str) -> Option<&'a str> {
    run[field].as_str().filter(|value| !value.is_empty())
}

/// The word before the number in the key of a wait for the payer's balance: the person who pays
/// reads another sentence than anybody else, in a notification of its own.
fn balance_word(payer: bool) -> &'static str {
    if payer {
        "balance-owner"
    } else {
        "balance"
    }
}

/// Which limit notification an event belongs to, from its id: `balance-owner`, `balance`, or
/// `limit` for a usage limit. One notification never mixes them.
#[must_use]
pub fn limit_group(event_id: &str) -> &'static str {
    let word = event_id.rsplit(':').nth(1).unwrap_or("");
    let word = word.strip_prefix("resumed-").unwrap_or(word);
    [true, false]
        .map(balance_word)
        .into_iter()
        .find(|known| *known == word)
        .unwrap_or("limit")
}

/// The push event a saved `run` gives, or `None`. `owner` is the chat's owner (the account whose
/// database holds the run). A run's own fields only: this costs no SQL.
#[must_use]
pub fn run_event(run: &Value, owner: &str) -> Option<Event> {
    let id = text(run, "id")?;
    let status = run["status"].as_str().unwrap_or("");
    let epoch = run["lease_epoch"].as_u64().unwrap_or(0);
    let requester = text(run, "requester_user_id").unwrap_or(owner);
    let limit_wait = run["limit_wait"].as_u64();
    let event = |kind: Kind, suffix: String, person: &str| {
        Some(Event {
            kind,
            key: format!("run:{id}:push:{suffix}"),
            person: person.to_owned(),
        })
    };
    // Stopped by the person themselves, or a component pause that restores itself: nothing.
    if run["stopped_by"] == "user" {
        return None;
    }
    match status {
        "waiting_approval" => {
            let card = text(&run["pending"], "id")?;
            // Only the chat's owner decides, whoever asked (docs/shared-conversations.md).
            event(Kind::Approval, format!("approval:{card}"), owner)
        }
        "recovery" => event(Kind::Decision, format!("decision:{epoch}"), requester),
        "failed" | "stopped" => event(Kind::Stopped, format!("{status}:{epoch}"), requester),
        "paused" if !run["component_pause"].is_null() => None,
        "paused" => match limit_wait {
            // Going by the mark, never by the words. A run a pass continued keeps its mark until
            // a model answers; paused for something else by then, it does not wait.
            _ if run["balance_wait"]["wait"].is_u64() && run["balance_wait"]["resumed"] != true => {
                let mark = &run["balance_wait"];
                let word = balance_word(mark["owner"] == true);
                event(Kind::Limited, format!("{word}:{}", mark["wait"]), requester)
            }
            Some(wait) if text(run, "error").is_some_and(|e| e.starts_with(DAILY_LIMIT)) => {
                event(Kind::Limited, format!("limited:{wait}"), requester)
            }
            _ => event(Kind::Stopped, format!("paused:{epoch}"), requester),
        },
        // Going on after a wait for balance, but no model answered yet.
        "running" | "queued" if run["balance_wait"]["wait"].is_u64() => None,
        "running" | "queued" => match (limit_wait, run["push_resumed"].as_u64()) {
            (Some(wait), _) => event(Kind::Limited, format!("limited:{wait}"), requester),
            (None, Some(resumed)) if status == "running" => {
                let word = match run["push_resumed_payer"].as_bool() {
                    Some(payer) => format!("resumed-{}", balance_word(payer)),
                    None => "resumed".to_owned(),
                };
                event(Kind::Resumed, format!("{word}:{resumed}"), requester)
            }
            _ => None,
        },
        "completed" if run["module_silent"] == true || run["compaction_only"] == true => None,
        "completed" => event(Kind::Completed, format!("completed:{epoch}"), requester),
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    fn kind_key(run: &Value) -> Option<(Kind, String, String)> {
        run_event(run, "owner").map(|event| (event.kind, event.key, event.person))
    }

    #[test]
    fn every_status_gives_its_event_or_nothing() {
        let run = |status: &str| json!({"id":"r","status":status,"lease_epoch":3});
        assert_eq!(
            kind_key(&run("failed")),
            Some((Kind::Stopped, "run:r:push:failed:3".into(), "owner".into()))
        );
        assert_eq!(kind_key(&run("stopped")).unwrap().1, "run:r:push:stopped:3");
        assert_eq!(kind_key(&run("paused")).unwrap().1, "run:r:push:paused:3");
        assert_eq!(kind_key(&run("recovery")).unwrap().0, Kind::Decision);
        assert_eq!(
            kind_key(&run("completed")).unwrap().1,
            "run:r:push:completed:3"
        );
        for silent in ["cancelled", "running", "queued", "waiting", ""] {
            assert_eq!(kind_key(&run(silent)), None, "{silent}");
        }
        assert_eq!(kind_key(&json!({"status":"failed"})), None);
    }

    #[test]
    fn silent_cases_stage_nothing() {
        for run in [
            json!({"id":"r","status":"failed","stopped_by":"user"}),
            json!({"id":"r","status":"paused","component_pause":{"version":1}}),
            json!({"id":"r","status":"completed","module_silent":true}),
            json!({"id":"r","status":"completed","compaction_only":true}),
            json!({"id":"r","status":"waiting_approval","pending":{}}),
        ] {
            assert_eq!(kind_key(&run), None, "{run}");
        }
    }

    #[test]
    fn an_approval_goes_to_the_chat_owner_one_per_card() {
        let approval = |card: &str, owner: Value| {
            run_event(
                &json!({"id":"r","status":"waiting_approval","requester_user_id":"req",
                    "pending":{"id":card,"authorization":{"owner_user_id":owner}}}),
                "chat-owner",
            )
            .unwrap()
        };
        let first = approval("c1", json!("cred-owner"));
        assert_eq!(first.kind, Kind::Approval);
        assert_eq!(first.key, "run:r:push:approval:c1");
        assert_eq!(first.person, "chat-owner");
        assert_eq!(approval("c1", Value::Null).person, "chat-owner");
        assert_ne!(approval("c2", Value::Null).key, first.key);
        let no_requester = run_event(
            &json!({"id":"r","status":"waiting_approval","pending":{"id":"c"}}),
            "chat-owner",
        )
        .unwrap();
        assert_eq!(no_requester.person, "chat-owner");
    }

    #[test]
    fn a_limit_wait_and_its_end_each_give_one_event() {
        let daily = json!({"id":"r","status":"paused","limit_wait":2,
            "error":"Daily usage limit reached: your account level allows 5 model turns a day."});
        assert_eq!(kind_key(&daily).unwrap().1, "run:r:push:limited:2");
        // A provider wait: the run stays queued with the marker.
        let waiting = json!({"id":"r","status":"queued","limit_wait":1});
        assert_eq!(kind_key(&waiting).unwrap().0, Kind::Limited);
        // Another pause with an old marker is a stop.
        let other = json!({"id":"r","status":"paused","limit_wait":2,"error":"Paused"});
        assert_eq!(kind_key(&other).unwrap().0, Kind::Stopped);
        let resumed = json!({"id":"r","status":"running","push_resumed":2});
        assert_eq!(kind_key(&resumed).unwrap().1, "run:r:push:resumed:2");
        assert_eq!(
            kind_key(&json!({"id":"r","status":"queued","push_resumed":2})),
            None
        );
    }

    #[test]
    fn a_wait_for_balance_gives_one_event_and_nothing_until_a_model_answers() {
        let wait = |status: &str, payer: bool| {
            json!({"id":"r","status":status,"lease_epoch":4,"error":"Neutral.",
                "balance_wait":{"wait":3,"since":1,"reason":"UsedUp","owner":payer}})
        };
        for (payer, word) in [(true, "balance-owner"), (false, "balance")] {
            let (kind, key, _) = kind_key(&wait("paused", payer)).unwrap();
            assert_eq!(
                (kind, key.as_str()),
                (Kind::Limited, &*format!("run:r:push:{word}:3"))
            );
            assert_eq!(limit_group(&format!("owner:{key}")), word);
            // Continued: nobody is told "paused" about a chat that is going again.
            for status in ["queued", "running"] {
                assert_eq!(kind_key(&wait(status, payer)), None);
            }
            let answered = json!({"id":"r","status":"running","push_resumed":3,
                "push_resumed_payer":payer});
            let (kind, key, _) = kind_key(&answered).unwrap();
            assert_eq!(kind, Kind::Resumed);
            assert_eq!(
                limit_group(&key),
                word,
                "it replaces the one about the wait"
            );
        }
        let mut other = wait("paused", true);
        other["balance_wait"]["resumed"] = json!(true);
        assert_eq!(kind_key(&other).unwrap().0, Kind::Stopped);
        assert_eq!(limit_group("owner:run:r:push:limited:2"), "limit");
        assert_eq!(limit_group("owner:run:r:push:resumed:2"), "limit");
        // The release before this one read a waiting run as a plain pause (its rule: only the
        // daily limit's words make a limit event), so after a rollback it finds no event with a
        // balance key and drops the job.
        let before = |run: &Value| format!("run:r:push:paused:{}", run["lease_epoch"]);
        assert_ne!(
            kind_key(&wait("paused", true)).unwrap().1,
            before(&wait("paused", true))
        );
    }

    #[test]
    fn kinds_round_trip_and_never_name_an_event_list_type() {
        for kind in KINDS {
            assert_eq!(Kind::parse(kind.as_str()), Some(kind));
            assert!(kind.as_str().starts_with("push."));
            assert!(!crate::staging::supported(kind.as_str()));
        }
        assert_eq!(Kind::parse("run.completed"), None);
        assert!(Kind::Approval.needs_you() && !Kind::Completed.needs_you());
        assert!(Kind::Help.needs_you());
        assert_eq!(Kind::Approval.lifetime(), 86_400);
        assert_eq!(Kind::Resumed.lifetime(), 1800);
    }
}
