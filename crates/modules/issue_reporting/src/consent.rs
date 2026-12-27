//! Issue reports an agent wrote for someone who is not an administrator wait here for that
//! person's Send (docs/issue-reporting.md, "Consent before filing"). Pure rules over the stored
//! list; the store keeps it in the chat owner's own encrypted store under [`key`], changed only
//! through one locked read-change-write so the agent and the person answering never undo each
//! other's change.
use crate::WriteArgs;
use serde_json::{json, Value};
use std::collections::HashSet;

/// The list of one chat: `issue_consent:<root chat id>`.
pub const KEY_PREFIX: &str = "issue_consent:";
/// Reports waiting in one chat at most.
pub const MAX_WAITING: usize = 20;
/// How long a report waits for an answer before it is dropped unsent.
pub const WAIT_SECONDS: i64 = 7 * 86_400;
/// `issue_write` writes per person per UTC day, for someone who is not an administrator
/// (waiting reports count too, so the list cannot grow past it).
pub const DAILY_WRITES: i64 = 20;
/// The same for an administrator's own turns: high, but a looping agent still stops.
pub const DAILY_WRITES_ADMINISTRATOR: i64 = 200;

/// The stored key for chat `sid`.
pub fn key(sid: &str) -> String {
    format!("{KEY_PREFIX}{sid}")
}

/// Why a report was not added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The person chose "Don't ask again in this chat".
    Quiet,
    /// [`MAX_WAITING`] reports already wait.
    Full,
}

/// One waiting report: who answers it, when and in which run the agent wrote it, the chat it
/// came from (a sub-agent's chat waits in its main chat), and the exact fields the card shows.
pub fn item(
    id: &str,
    requester: &str,
    at: i64,
    run_id: &str,
    session_id: &str,
    args: &WriteArgs,
) -> Value {
    json!({"id": id, "requester": requester, "at": at, "run_id": run_id, "session_id": session_id,
        "fields": serde_json::to_value(args).unwrap_or(Value::Null)})
}

/// The stored list with items older than [`WAIT_SECONDS`] removed; `None` when nothing is left
/// to keep (no item and no "quiet" choice).
pub fn pruned(list: Option<Value>, now: i64) -> Option<Value> {
    let mut list = list.filter(Value::is_object)?;
    if let Some(items) = list["items"].as_array_mut() {
        items.retain(|item| {
            item["at"]
                .as_i64()
                .is_some_and(|at| now - at < WAIT_SECONDS)
        });
    }
    let empty = list["items"].as_array().is_none_or(Vec::is_empty);
    (list["quiet"]
        .as_array()
        .is_some_and(|quiet| !quiet.is_empty())
        || !empty)
        .then_some(list)
}

/// Whether `requester` chose "Don't ask again" in this chat.
pub fn is_quiet(list: &Value, requester: &str) -> bool {
    list["quiet"]
        .as_array()
        .is_some_and(|quiet| quiet.iter().any(|who| who == requester))
}

/// `list` with `item` added, or why not.
pub fn add(list: Option<Value>, item: Value, now: i64) -> (Option<Value>, Result<(), Refusal>) {
    let mut list = pruned(list, now).unwrap_or_else(|| json!({"items": []}));
    if is_quiet(&list, item["requester"].as_str().unwrap_or("")) {
        return (Some(list), Err(Refusal::Quiet));
    }
    if !list["items"].is_array() {
        list["items"] = json!([]);
    }
    let items = list["items"].as_array_mut().expect("items is an array");
    if items.len() >= MAX_WAITING {
        return (Some(list), Err(Refusal::Full));
    }
    items.push(item);
    (Some(list), Ok(()))
}

/// The waiting item `id` that `requester` may answer.
pub fn find(list: Option<&Value>, id: &str, requester: &str) -> Option<Value> {
    list?["items"]
        .as_array()?
        .iter()
        .find(|item| item["id"] == id && item["requester"] == requester)
        .cloned()
}

/// How long a "sending" mark holds before another Send may try the same item again (the first
/// attempt stopped midway; filing is one transaction that first looks for the item id, so a
/// retry never files twice).
pub const SENDING_SECONDS: i64 = 60;

/// `list` with item `id` marked as being sent by `requester`, and that item; `None` when there is
/// no such item for them or another Send of it is under way. The item stays in the list until it
/// is filed, so a stop between marking and filing loses nothing.
pub fn mark_sending(
    list: Option<Value>,
    id: &str,
    requester: &str,
    now: i64,
) -> (Option<Value>, Option<Value>) {
    let Some(mut list) = list else {
        return (None, None);
    };
    let found = list["items"].as_array_mut().and_then(|items| {
        items
            .iter_mut()
            .find(|item| item["id"] == id && item["requester"] == requester)
    });
    let Some(item) = found else {
        return (Some(list), None);
    };
    if item["sending"]
        .as_i64()
        .is_some_and(|at| now - at < SENDING_SECONDS)
    {
        return (Some(list), None);
    }
    item["sending"] = json!(now);
    let item = item.clone();
    (Some(list), Some(item))
}

/// Whether `requester`'s item `id` is being sent right now (a fresh "sending" mark).
pub fn is_sending(list: Option<&Value>, id: &str, requester: &str, now: i64) -> bool {
    find(list, id, requester).is_some_and(|item| {
        item["sending"]
            .as_i64()
            .is_some_and(|at| now - at < SENDING_SECONDS)
    })
}

/// `list` with item `id`'s "sending" mark cleared (its filing failed; it waits again).
pub fn unmark_sending(list: Option<Value>, id: &str) -> Option<Value> {
    let mut list = list?;
    if let Some(item) = list["items"]
        .as_array_mut()
        .and_then(|items| items.iter_mut().find(|item| item["id"] == id))
    {
        if let Some(fields) = item.as_object_mut() {
            fields.remove("sending");
        }
    }
    Some(list)
}

/// `list` without item `id`.
pub fn without(list: Option<Value>, id: &str, now: i64) -> Option<Value> {
    let mut list = list?;
    if let Some(items) = list["items"].as_array_mut() {
        items.retain(|item| item["id"] != id);
    }
    pruned(Some(list), now)
}

/// `list` after `requester` chose "Don't ask again in this chat": their waiting items go,
/// and later reports for them are refused.
pub fn quieted(list: Option<Value>, requester: &str, now: i64) -> Option<Value> {
    let mut list = list
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({"items": []}));
    if let Some(items) = list["items"].as_array_mut() {
        // A report already being sent stays until its Send ends.
        items.retain(|item| {
            item["requester"] != requester
                || item["sending"]
                    .as_i64()
                    .is_some_and(|at| now - at < SENDING_SECONDS)
        });
    }
    if !is_quiet(&list, requester) {
        if !list["quiet"].is_array() {
            list["quiet"] = json!([]);
        }
        list["quiet"]
            .as_array_mut()
            .expect("quiet is an array")
            .push(json!(requester));
    }
    pruned(Some(list), now)
}

/// `list` without the items written in `runs` (an undo removed those turns).
pub fn without_runs(list: Option<Value>, runs: &HashSet<String>, now: i64) -> Option<Value> {
    let mut list = list?;
    if let Some(items) = list["items"].as_array_mut() {
        items.retain(|item| !runs.contains(item["run_id"].as_str().unwrap_or("")));
    }
    pruned(Some(list), now)
}

/// The items `requester` answers, oldest first, as the card shows them.
pub fn for_requester(list: Option<&Value>, requester: &str, now: i64) -> Vec<Value> {
    let Some(items) = list.and_then(|list| list["items"].as_array()) else {
        return Vec::new();
    };
    let mut mine: Vec<Value> = items
        .iter()
        .filter(|item| item["requester"] == requester)
        .filter(|item| {
            item["at"]
                .as_i64()
                .is_some_and(|at| now - at < WAIT_SECONDS)
        })
        .map(|item| json!({"id": item["id"], "at": item["at"], "fields": item["fields"]}))
        .collect();
    mine.sort_by_key(|item| item["at"].as_i64().unwrap_or(0));
    mine
}

/// How many of `requester`'s reports wait in this list that were written at or after `since`
/// (today's start for the daily limit: a report waiting from an earlier day used that day).
pub fn waiting(list: Option<&Value>, requester: &str, since: i64) -> i64 {
    list.and_then(|list| list["items"].as_array())
        .map_or(0, |items| {
            items
                .iter()
                .filter(|item| item["requester"] == requester)
                .filter(|item| item["at"].as_i64().is_some_and(|at| at >= since))
                .count() as i64
        })
}

/// The sentence for a write over the daily limit.
pub fn limit_sentence(limit: i64, now: i64) -> String {
    let hours = ((86_400 - now.rem_euclid(86_400)) + 3_599) / 3_600;
    format!(
        "You've reached today's limit of {limit} issue reports; you can send more after 00:00 UTC (in {hours} hours)."
    )
}

/// The refusal when an agent's guests together reached today's visitor limit.
pub fn visitors_limit_sentence(now: i64) -> String {
    let hours = ((86_400 - now.rem_euclid(86_400)) + 3_599) / 3_600;
    format!(
        "Visitors of this agent have sent as many issue reports as they may today; you can send one after 00:00 UTC (in {hours} hours)."
    )
}

/// The card's line on what is sent and under what name: an account's name, or for a guest
/// (`guest`) no name at all, only a visitor number.
pub fn sent_as_sentence(guest: bool) -> &'static str {
    if guest {
        "Sent as a visitor, with no name or email, only a visitor number, with a link to this chat, and kept. You can\u{2019}t take it back."
    } else {
        "Sent under your account name, with a link to this chat, and kept. You can\u{2019}t take it back."
    }
}

/// The start of `now`'s UTC day.
pub fn day_start(now: i64) -> i64 {
    now - now.rem_euclid(86_400)
}

/// The sentence on the card about who can already open the chat, chosen from its own setting
/// and whether the person asked is the chat's owner (`owner`): "you" for the owner, "the chat's
/// owner" for someone else taking part.
pub fn access_sentence(privacy: &str, owner: bool) -> &'static str {
    match (privacy == "operator_reviewable", owner) {
        (false, true) => "Administrators can't open this chat unless you allow it.",
        (false, false) => "Administrators can't open this chat unless the chat's owner allows it.",
        (true, true) => {
            "The people who run this agent may be able to join this chat. Other administrators can't open it unless you allow it."
        }
        (true, false) => {
            "The people who run this agent may be able to join this chat. Other administrators can't open it unless the chat's owner allows it."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(title: &str) -> WriteArgs {
        WriteArgs {
            action: "submit".into(),
            kind: Some("bug".into()),
            feature: Some("Files".into()),
            title: Some(title.into()),
            symptom: Some("It stops".into()),
            evidence: Some("At 99%".into()),
            ..WriteArgs::default()
        }
    }

    #[test]
    /// Items keep who answers, when and in which run they were written; a list is capped, old
    /// items fall out, and only the requester's own items are shown or found.
    fn the_list_holds_each_persons_reports_for_a_week() {
        let now = 1_000_000;
        let mut list = None;
        for n in 0..MAX_WAITING {
            let (next, added) = add(
                list,
                item(&format!("i{n}"), "mia", now, "r1", "s1", &args("t")),
                now,
            );
            assert_eq!(added, Ok(()));
            list = next;
        }
        let (list, full) = add(list, item("over", "mia", now, "r1", "s1", &args("t")), now);
        assert_eq!(full, Err(Refusal::Full));
        assert!(find(list.as_ref(), "i0", "mia").is_some());
        assert!(find(list.as_ref(), "i0", "ben").is_none());
        assert_eq!(for_requester(list.as_ref(), "ben", now).len(), 0);
        assert_eq!(
            for_requester(list.as_ref(), "mia", now)[0]["fields"]["title"],
            "t"
        );
        assert!(pruned(list, now + WAIT_SECONDS).is_none());
    }

    #[test]
    /// "Don't ask again" drops that person's items and refuses new ones; others are unaffected.
    fn dont_ask_again_is_per_person() {
        let now = 50;
        let (list, _) = add(None, item("a", "mia", now, "r1", "s1", &args("t")), now);
        let (list, _) = add(list, item("b", "ben", now, "r1", "s1", &args("t")), now);
        let list = quieted(list, "mia", now);
        assert!(find(list.as_ref(), "a", "mia").is_none());
        assert!(find(list.as_ref(), "b", "ben").is_some());
        let (list, refused) = add(list, item("c", "mia", now, "r2", "s1", &args("t")), now);
        assert_eq!(refused, Err(Refusal::Quiet));
        let (_, added) = add(list, item("d", "ben", now, "r2", "s1", &args("t")), now);
        assert_eq!(added, Ok(()));
    }

    #[test]
    /// Undoing a turn removes the reports written in it.
    fn undo_removes_the_runs_reports() {
        let (list, _) = add(None, item("a", "mia", 1, "r1", "s1", &args("t")), 1);
        let (list, _) = add(list, item("b", "mia", 1, "r2", "s1", &args("t")), 1);
        let list = without_runs(list, &HashSet::from(["r1".to_owned()]), 1);
        assert!(find(list.as_ref(), "a", "mia").is_none());
        assert!(find(list.as_ref(), "b", "mia").is_some());
        assert!(without(list, "b", 1).is_none());
    }

    #[test]
    /// Send marks the item and leaves it listed until it is filed: a second Send meanwhile gets
    /// nothing, a stale mark may be retried, and a failure puts the item back to waiting.
    fn sending_keeps_the_item_until_it_is_filed() {
        let (list, _) = add(None, item("a", "mia", 1, "r1", "s1", &args("t")), 1);
        let (list, taken) = mark_sending(list, "a", "mia", 10);
        assert_eq!(taken.unwrap()["id"], "a");
        assert!(find(list.as_ref(), "a", "mia").is_some());
        let (list, again) = mark_sending(list, "a", "mia", 20);
        assert!(again.is_none());
        let (list, stale) = mark_sending(list, "a", "mia", 10 + SENDING_SECONDS);
        assert!(stale.is_some());
        let list = unmark_sending(list, "a");
        assert!(find(list.as_ref(), "a", "mia")
            .unwrap()
            .get("sending")
            .is_none());
        let (list, other) = mark_sending(list, "a", "ben", 500);
        assert!(other.is_none());
        assert!(without(list, "a", 500).is_none());
    }

    #[test]
    fn the_limit_sentence_names_the_hours_left() {
        assert!(limit_sentence(20, 86_400 * 3 + 3_600 * 22).contains("(in 2 hours)"));
        assert_eq!(day_start(86_400 * 3 + 5), 86_400 * 3);
    }

    #[test]
    /// The chat's owner reads "you"; someone else taking part reads "the chat's owner".
    fn the_owner_reads_you() {
        assert!(access_sentence("private", true).ends_with("unless you allow it."));
        assert!(access_sentence("private", false).ends_with("unless the chat's owner allows it."));
        assert!(access_sentence("operator_reviewable", true).ends_with("unless you allow it."));
    }

    #[test]
    /// A report being sent can't be dropped by "Don't ask again", and today's limit counts only
    /// reports written today.
    fn a_report_being_sent_stays_and_old_ones_use_their_own_day() {
        let (list, _) = add(None, item("a", "mia", 1_000, "r1", "s1", &args("A")), 1_000);
        let (list, _) = add(
            list,
            item("b", "mia", 90_000, "r2", "s1", &args("B")),
            90_000,
        );
        let (list, taken) = mark_sending(list, "b", "mia", 90_010);
        assert!(taken.is_some());
        assert!(is_sending(list.as_ref(), "b", "mia", 90_020));
        assert_eq!(waiting(list.as_ref(), "mia", day_start(90_020)), 1);
        let list = quieted(list, "mia", 90_020);
        assert!(find(list.as_ref(), "a", "mia").is_none());
        assert!(find(list.as_ref(), "b", "mia").is_some());
        assert!(!is_sending(
            list.as_ref(),
            "b",
            "mia",
            90_010 + SENDING_SECONDS
        ));
    }
}
