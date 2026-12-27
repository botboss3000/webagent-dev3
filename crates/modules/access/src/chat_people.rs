//! Who else takes part in a conversation, and each person's own choices in it
//! (docs/shared-conversations.md). Pure rules over the owner's records, no storage.
//!
//! The session record carries `people` only once someone other than the owner joined or wrote:
//! `{"revision": n, "members": {"<uid>": {"name", "role", "state", "wrote"}}}`, or once the owner
//! let joined people invite (`"invite": true`). A member who joined with only the part from joining
//! has `history_from`, a guest account `"guest": true`.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const JOINED: &str = "joined";
pub const LEFT: &str = "left";
pub const REMOVED: &str = "removed";
pub const OWNER: &str = "owner";
pub const STAFF: &str = "staff";
/// Role of a person who came in by an invitation.
pub const PARTICIPANT: &str = "joined";

/// Which part of a chat a person sees.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryFrom {
    Whole,
    /// Chat rows from `seq` on (their own "joined" line), written at `at`.
    From {
        seq: i64,
        at: u64,
    },
    /// Their record cannot be read: nothing is shown.
    Nothing,
}

/// The part of the chat `user` sees. Only somebody who joined with the part from joining is
/// limited; a record that cannot be read, or that others have while this person is missing in it,
/// shows nothing. The caller answers for the owner.
pub fn history_from(session: &Value, user: &str) -> HistoryFrom {
    if session["operator_joined"][user] == true || session["people"].is_null() {
        return HistoryFrom::Whole;
    }
    let Some(member) = session["people"]["members"]
        .as_object()
        .and_then(|members| members.get(user))
        .and_then(Value::as_object)
    else {
        return HistoryFrom::Nothing;
    };
    if member.get("role").is_some_and(|role| role == OWNER) {
        return HistoryFrom::Whole;
    }
    let Some(from) = member.get("history_from") else {
        return HistoryFrom::Whole;
    };
    match (from["seq"].as_i64(), from["at"].as_u64()) {
        (Some(seq), Some(at)) if seq > 0 => HistoryFrom::From { seq, at },
        _ => HistoryFrom::Nothing,
    }
}

/// Whether people who joined may invite others.
pub fn may_invite(session: &Value) -> bool {
    session["people"]["invite"] == true
}

/// Lets joined people invite others, or no longer. True and a new revision only on a change.
pub fn set_invite(session: &mut Value, on: bool) -> bool {
    if may_invite(session) == on {
        return false;
    }
    let people = &mut session["people"];
    if !people.is_object() {
        *people = json!({"members": {}});
    }
    if on {
        people["invite"] = json!(true);
    } else if let Some(fields) = people.as_object_mut() {
        fields.remove("invite");
    }
    people["revision"] = json!(people["revision"].as_u64().unwrap_or(0) + 1);
    true
}

/// Whether the owner sent the agent's staff away: nobody of them comes in until the owner asks for
/// help again. Anything stored but `false` counts as closed.
pub fn staff_closed(session: &Value) -> bool {
    !matches!(session["staff_closed"], Value::Null | Value::Bool(false))
}

/// Closes the conversation to staff, or lets them in again. True and a new revision of the people
/// record, which keeps the mark through a save of an older copy, only on a change.
pub fn set_staff_closed(session: &mut Value, closed: bool) -> bool {
    if staff_closed(session) == closed {
        return false;
    }
    if closed {
        session["staff_closed"] = json!(true);
    } else if let Some(fields) = session.as_object_mut() {
        fields.remove("staff_closed");
    }
    let people = &mut session["people"];
    if !people.is_object() {
        *people = json!({"members": {}});
    }
    people["revision"] = json!(people["revision"].as_u64().unwrap_or(0) + 1);
    true
}

/// Whether anyone but the owner is in this conversation or has written in it. A `people` record
/// that cannot be read counts as somebody, so nothing is relaxed on a damaged record.
pub fn others_involved(session: &Value) -> bool {
    if session["operator_joined"]
        .as_object()
        .is_some_and(|staff| !staff.is_empty())
    {
        return true;
    }
    if session["people"].is_null() {
        return false;
    }
    let Some(members) = session["people"]["members"].as_object() else {
        return true;
    };
    members.values().any(|member| {
        member["role"] != OWNER && (member["state"] == JOINED || member["wrote"] == true)
    })
}

/// (name, role) of a member; the name is the account id when none was recorded. `None` when the
/// person is not in the record.
pub fn speaker<'a>(session: &'a Value, user: &str) -> Option<(&'a str, &'a str)> {
    let (id, member) = session["people"]["members"]
        .as_object()?
        .get_key_value(user)?;
    let role = member["role"].as_str()?;
    let name = member["name"]
        .as_str()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(id.as_str());
    Some((name, role))
}

/// Whether `user` came into the conversation as a guest: their name is only what they typed.
pub fn is_guest(session: &Value, user: &str) -> bool {
    session["people"]["members"][user]["guest"] == true
}

/// `name` as text about a person shows it: a guest's is marked, since anybody can type any name.
pub fn shown_as(name: &str, guest: bool) -> String {
    if guest {
        format!("{name} (guest)")
    } else {
        name.to_owned()
    }
}

/// Whether `user` is recorded as in the conversation now.
pub fn is_joined(session: &Value, user: &str) -> bool {
    session["people"]["members"]
        .as_object()
        .and_then(|members| members.get(user))
        .is_some_and(|member| member["state"] == JOINED)
}

/// Stores `member` as `user`'s entry and counts the change.
fn store_member(session: &mut Value, owner: (&str, &str), user: &str, member: Value) {
    let people = &mut session["people"];
    if !people["members"].is_object() {
        *people = json!({"revision": people["revision"].as_u64().unwrap_or(0), "members": {}});
    }
    let named = people["members"][owner.0]["name"]
        .as_str()
        .is_some_and(|name| !name.is_empty() || owner.1.is_empty());
    if !named {
        people["members"][owner.0] = json!({"name": owner.1, "role": OWNER, "state": JOINED});
    }
    people["members"][user] = member;
    people["revision"] = json!(people["revision"].as_u64().unwrap_or(0) + 1);
}

/// Somebody other than the owner, as `set_person` records them.
#[derive(Clone, Copy, Debug)]
pub struct Person<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub role: &'a str,
    pub guest: bool,
}

/// Adds or changes a member (`owner` is (id, name)). What the person wrote stays recorded, staff
/// already in stay staff, and leaving keeps the role. `history` counts only when they come in:
/// somebody already in keeps the part they see. True and a new revision only when something changed.
pub fn set_person(
    session: &mut Value,
    owner: (&str, &str),
    person: &Person<'_>,
    state: &str,
    history: Option<HistoryFrom>,
) -> bool {
    let user = person.id;
    if user.is_empty() || user == owner.0 {
        return false;
    }
    let before = session["people"]["members"]
        .get(user)
        .cloned()
        .unwrap_or(Value::Null);
    let mut member = before.clone();
    if !member.is_object() {
        member = json!({});
    }
    let kept = before["role"]
        .as_str()
        .filter(|kept| state != JOINED || (before["state"] == JOINED && *kept == STAFF));
    member["role"] = json!(kept.unwrap_or(person.role));
    member["name"] = json!(person.name);
    member["state"] = json!(state);
    if state == JOINED {
        if person.guest {
            member["guest"] = json!(true);
        } else if let Some(fields) = member.as_object_mut() {
            fields.remove("guest");
        }
        if before["state"] != JOINED {
            match history {
                Some(HistoryFrom::Whole) => {
                    if let Some(fields) = member.as_object_mut() {
                        fields.remove("history_from");
                    }
                }
                Some(HistoryFrom::From { seq, at }) => {
                    member["history_from"] = json!({"seq": seq, "at": at});
                }
                Some(HistoryFrom::Nothing) => member["history_from"] = Value::Null,
                None => {}
            }
        }
    }
    if member == before {
        return false;
    }
    store_member(session, owner, user, member);
    true
}

/// Marks that someone other than the owner wrote here. A person not recorded yet (staff who joined
/// before this record existed) gets an entry. True only when something changed.
pub fn set_wrote(session: &mut Value, owner: &str, user: &str) -> bool {
    if user.is_empty() || user == owner {
        return false;
    }
    let before = &session["people"]["members"][user];
    if before["wrote"] == true {
        return false;
    }
    let mut member = if before.is_object() {
        before.clone()
    } else {
        let role = if session["operator_joined"][user] == true {
            STAFF
        } else {
            PARTICIPANT
        };
        json!({"name": "", "role": role, "state": LEFT})
    };
    member["wrote"] = json!(true);
    store_member(session, (owner, ""), user, member);
    true
}

/// What a fork keeps: the owner and whoever wrote in the copied history, none of them in it and
/// without their rights in the original.
pub fn forked(session: &mut Value) {
    if let Some(people) = session
        .pointer_mut("/people")
        .and_then(Value::as_object_mut)
    {
        people.remove("invite");
    }
    if let Some(members) = session
        .pointer_mut("/people/members")
        .and_then(Value::as_object_mut)
    {
        members.retain(|_, member| member["role"] == OWNER || member["wrote"] == true);
        for member in members.values_mut() {
            if member["role"] != OWNER {
                member["state"] = json!(LEFT);
            }
            if let Some(fields) = member.as_object_mut() {
                fields.remove("history_from");
            }
        }
        if members.values().any(|member| member["role"] != OWNER) {
            return;
        }
    }
    if let Some(fields) = session.as_object_mut() {
        fields.remove("people");
    }
}

/// `person`'s part of a chat's mode, model or ability record. The owner's is the record itself
/// without the others' choices; anyone else's is under `people`, `None` when they chose nothing.
pub fn choices_of(record: &Value, owner: &str, person: &str) -> Option<Value> {
    if person == owner {
        let mut own = record.clone();
        if let Some(fields) = own.as_object_mut() {
            fields.remove("people");
        }
        return Some(own);
    }
    record["people"]
        .get(person)
        .filter(|choice| choice.is_object())
        .cloned()
}

/// The record to save when `person` chose `value`: the owner's fields and everyone else's choices
/// stay as they are. `empty` stands in for the owner's part when nothing is stored yet.
pub fn choices_put(
    record: Option<&Value>,
    empty: Value,
    owner: &str,
    person: &str,
    value: Value,
) -> Value {
    if person == owner {
        let mut next = value;
        if let Some(people) = record.and_then(|record| record.get("people")) {
            next["people"] = people.clone();
        }
        return next;
    }
    let mut next = record.cloned().unwrap_or(empty);
    if !next["people"].is_object() {
        next["people"] = json!({});
    }
    next["people"][person] = value;
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANA: (&str, &str) = ("ana", "Ana");

    fn person<'a>(id: &'a str, role: &'a str) -> Person<'a> {
        Person {
            id,
            name: "Bob",
            role,
            guest: false,
        }
    }
    fn join(session: &mut Value, user: &str, role: &str) -> bool {
        set_person(session, ANA, &person(user, role), JOINED, None)
    }
    fn enter(session: &mut Value, user: &str, history: HistoryFrom) -> bool {
        set_person(
            session,
            ANA,
            &person(user, PARTICIPANT),
            JOINED,
            Some(history),
        )
    }
    fn go(session: &mut Value, user: &str, state: &str) -> bool {
        set_person(session, ANA, &person(user, PARTICIPANT), state, None)
    }

    #[test]
    fn others_count_while_in_or_once_they_wrote() {
        let mut session = json!({"id":"s"});
        assert!(!others_involved(&session));
        assert!(join(&mut session, "bob", PARTICIPANT));
        assert!(others_involved(&session));
        assert!(go(&mut session, "bob", LEFT));
        assert!(!others_involved(&session));
        assert!(join(&mut session, "bob", PARTICIPANT));
        assert!(set_wrote(&mut session, "ana", "bob"));
        assert!(go(&mut session, "bob", REMOVED));
        assert!(others_involved(&session));
        assert!(!is_joined(&session, "bob"));
        assert_eq!(speaker(&session, "bob"), Some(("Bob", PARTICIPANT)));
        assert_eq!(speaker(&session, "ana"), Some(("Ana", OWNER)));
        assert_eq!(speaker(&session, "eve"), None);
    }

    #[test]
    fn the_owner_alone_is_nobody_else_and_a_damaged_record_is_somebody() {
        let owner = json!({"people":{"revision":1,"members":{
            "ana":{"name":"Ana","role":"owner","state":"joined","wrote":true}}}});
        assert!(!others_involved(&owner));
        assert!(others_involved(&json!({"operator_joined":{"sam":true}})));
        assert!(!others_involved(&json!({"operator_joined":{}})));
        for damaged in [json!([]), json!("x"), json!({"revision":1})] {
            assert!(others_involved(&json!({"people":damaged})));
        }
    }

    #[test]
    fn repeating_a_change_keeps_the_revision_and_staff_stay_staff() {
        let mut session = json!({"id":"s"});
        assert!(join(&mut session, "sam", STAFF));
        assert!(!join(&mut session, "sam", STAFF));
        assert!(!join(&mut session, "sam", PARTICIPANT));
        assert_eq!(session["people"]["revision"], 1);
        assert_eq!(speaker(&session, "sam").unwrap().1, STAFF);
        assert!(go(&mut session, "sam", LEFT));
        assert_eq!(speaker(&session, "sam").unwrap().1, STAFF);
        // Coming back by an invitation is as a participant.
        assert!(join(&mut session, "sam", PARTICIPANT));
        assert_eq!(speaker(&session, "sam").unwrap().1, PARTICIPANT);
        assert_eq!(session["people"]["revision"], 3);
    }

    #[test]
    fn writing_is_recorded_once_and_never_for_the_owner() {
        let mut session = json!({"id":"s","operator_joined":{"sam":true}});
        assert!(!set_wrote(&mut session, "ana", "ana"));
        assert!(!set_wrote(&mut session, "ana", ""));
        assert_eq!(session, json!({"id":"s","operator_joined":{"sam":true}}));
        assert!(set_wrote(&mut session, "ana", "sam"));
        assert!(!set_wrote(&mut session, "ana", "sam"));
        assert_eq!(speaker(&session, "sam"), Some(("sam", STAFF)));
    }

    #[test]
    fn a_fork_keeps_only_who_wrote_and_nobody_in_it() {
        let mut session = json!({"id":"s"});
        join(&mut session, "bob", PARTICIPANT);
        let mut silent = session.clone();
        forked(&mut silent);
        assert_eq!(silent, json!({"id":"s"}));
        set_wrote(&mut session, "ana", "bob");
        join(&mut session, "eve", PARTICIPANT);
        forked(&mut session);
        assert!(others_involved(&session) && !is_joined(&session, "bob"));
        assert_eq!(speaker(&session, "eve"), None);
        let mut plain = json!({"id":"s"});
        forked(&mut plain);
        assert_eq!(plain, json!({"id":"s"}));
    }

    #[test]
    fn a_cutoff_is_set_at_joining_and_cleared_by_a_whole_history_link() {
        let mut session = json!({"id":"s"});
        assert_eq!(history_from(&session, "bob"), HistoryFrom::Whole);
        let from = HistoryFrom::From { seq: 7, at: 100 };
        assert!(enter(&mut session, "bob", from));
        assert_eq!(history_from(&session, "bob"), from);
        // Already in: another link changes nothing.
        assert!(!enter(&mut session, "bob", HistoryFrom::Whole));
        assert_eq!(history_from(&session, "bob"), from);
        assert!(go(&mut session, "bob", LEFT));
        assert_eq!(history_from(&session, "bob"), from);
        let later = HistoryFrom::From { seq: 12, at: 200 };
        assert!(enter(&mut session, "bob", later));
        assert_eq!(history_from(&session, "bob"), later);
        assert!(go(&mut session, "bob", REMOVED));
        assert!(enter(&mut session, "bob", HistoryFrom::Whole));
        assert_eq!(history_from(&session, "bob"), HistoryFrom::Whole);
        assert_eq!(history_from(&session, "ana"), HistoryFrom::Whole);
        session["operator_joined"] = json!({"sam":true});
        assert_eq!(history_from(&session, "sam"), HistoryFrom::Whole);
        // Staff see the whole chat by their mark alone: without it their own cutoff counts again.
        assert!(go(&mut session, "bob", LEFT));
        assert!(enter(&mut session, "bob", later));
        session["people"]["members"]["bob"]["role"] = json!(STAFF);
        session["operator_joined"]["bob"] = json!(true);
        assert_eq!(history_from(&session, "bob"), HistoryFrom::Whole);
        session["operator_joined"] = json!({});
        assert_eq!(history_from(&session, "bob"), later);
    }

    #[test]
    fn a_damaged_cutoff_shows_nothing() {
        let mut session = json!({"id":"s"});
        assert!(join(&mut session, "bob", PARTICIPANT));
        assert_eq!(history_from(&session, "eve"), HistoryFrom::Nothing);
        for damaged in [
            Value::Null,
            json!(7),
            json!({}),
            json!({"seq":7}),
            json!({"seq":0,"at":1}),
            json!({"seq":-1,"at":1}),
            json!({"seq":"7","at":1}),
        ] {
            session["people"]["members"]["bob"]["history_from"] = damaged;
            assert_eq!(history_from(&session, "bob"), HistoryFrom::Nothing);
        }
        for damaged in [
            json!([]),
            json!({"revision":1}),
            json!({"members":{"bob":1}}),
        ] {
            assert_eq!(
                history_from(&json!({"people":damaged}), "bob"),
                HistoryFrom::Nothing
            );
        }
    }

    #[test]
    fn a_fork_keeps_no_cutoff_or_invite_right() {
        let mut session = json!({"id":"s"});
        enter(&mut session, "bob", HistoryFrom::From { seq: 7, at: 100 });
        set_wrote(&mut session, "ana", "bob");
        assert!(set_invite(&mut session, true));
        forked(&mut session);
        assert!(!may_invite(&session));
        assert!(session["people"]["members"]["bob"]
            .get("history_from")
            .is_none());
        // Only the right to invite was recorded: the fork carries nothing.
        let mut alone = json!({"id":"s"});
        assert!(set_invite(&mut alone, true));
        assert!(!others_involved(&alone));
        forked(&mut alone);
        assert_eq!(alone, json!({"id":"s"}));
    }

    #[test]
    fn only_a_change_raises_the_revision() {
        let mut session = json!({"id":"s"});
        assert!(!set_invite(&mut session, false));
        assert_eq!(session["people"], Value::Null);
        assert!(set_invite(&mut session, true));
        assert!(!set_invite(&mut session, true));
        assert_eq!(session["people"]["revision"], 1);
        assert!(join(&mut session, "bob", PARTICIPANT));
        assert!(may_invite(&session));
        assert_eq!(session["people"]["revision"], 2);
        assert!(set_invite(&mut session, false));
        assert_eq!(session["people"]["revision"], 3);
        assert!(is_joined(&session, "bob"));
        let guest = Person {
            guest: true,
            ..person("gus", PARTICIPANT)
        };
        assert!(set_person(&mut session, ANA, &guest, JOINED, None));
        assert!(!set_person(&mut session, ANA, &guest, JOINED, None));
        assert!(go(&mut session, "gus", LEFT));
        assert_eq!(session["people"]["members"]["gus"]["guest"], true);
        assert!(is_guest(&session, "gus") && !is_guest(&session, "nobody"));
        assert_eq!(shown_as("Gus", true), "Gus (guest)");
        assert_eq!(shown_as("Gus", false), "Gus");
        assert_eq!(session["people"]["revision"], 5);
    }

    #[test]
    fn closing_to_staff_is_marked_once_and_raises_the_revision() {
        let mut session = json!({"id":"s"});
        assert!(!set_staff_closed(&mut session, false));
        assert_eq!(session, json!({"id":"s"}));
        assert!(join(&mut session, "bob", PARTICIPANT));
        assert!(set_staff_closed(&mut session, true));
        assert!(!set_staff_closed(&mut session, true));
        assert!(staff_closed(&session) && is_joined(&session, "bob"));
        assert_eq!(session["people"]["revision"], 2);
        assert!(set_staff_closed(&mut session, false));
        assert!(session.get("staff_closed").is_none());
        assert_eq!(session["people"]["revision"], 3);
        assert!(staff_closed(&json!({"staff_closed":"damaged"})));
    }

    #[test]
    fn each_persons_choice_leaves_the_others_alone() {
        let owner = json!({"execution_mode":"auto","revision":2});
        // Nobody else chose: the owner's record is written as it always was.
        assert_eq!(
            choices_put(Some(&owner), json!({}), "ana", "ana", owner.clone()).to_string(),
            owner.to_string()
        );
        assert_eq!(choices_of(&owner, "ana", "ana").unwrap(), owner);
        assert_eq!(choices_of(&owner, "ana", "bob"), None);
        let ask = json!({"execution_mode":"ask","revision":1});
        let both = choices_put(Some(&owner), json!({}), "ana", "bob", ask.clone());
        let all = choices_put(Some(&both), json!({}), "ana", "eve", json!({"revision":9}));
        assert_eq!(choices_of(&all, "ana", "ana").unwrap(), owner);
        assert_eq!(choices_of(&all, "ana", "bob").unwrap(), ask);
        let plan = json!({"execution_mode":"plan","revision":3});
        let next = choices_put(Some(&all), json!({}), "ana", "ana", plan.clone());
        assert_eq!(choices_of(&next, "ana", "ana").unwrap(), plan);
        assert_eq!(choices_of(&next, "ana", "bob").unwrap(), ask);
        // Nothing stored for the owner yet.
        let first = choices_put(None, json!({"revision":0}), "ana", "bob", ask);
        assert_eq!(
            choices_of(&first, "ana", "ana").unwrap(),
            json!({"revision":0})
        );
    }
}
