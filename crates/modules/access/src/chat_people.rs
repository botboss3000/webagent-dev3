//! Who else takes part in a conversation, and each person's own choices in it
//! (docs/shared-conversations.md). Pure rules over the owner's records, no storage.
//!
//! The session record carries `people` only once someone other than the owner joined or wrote:
//! `{"revision": n, "members": {"<uid>": {"name", "role", "state", "wrote"}}}`.
use serde_json::{json, Value};

pub const JOINED: &str = "joined";
pub const LEFT: &str = "left";
pub const REMOVED: &str = "removed";
pub const OWNER: &str = "owner";
pub const STAFF: &str = "staff";
/// Role of a person who came in by an invitation.
pub const PARTICIPANT: &str = "joined";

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

/// Adds or changes a member (`owner` is (id, name)). What the person wrote stays recorded, staff
/// already in stay staff, and leaving keeps the role. True and a new revision only when something
/// changed.
pub fn set_person(
    session: &mut Value,
    owner: (&str, &str),
    user: &str,
    name: &str,
    role: &str,
    state: &str,
) -> bool {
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
    member["role"] = json!(kept.unwrap_or(role));
    member["name"] = json!(name);
    member["state"] = json!(state);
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

/// What a fork keeps: the owner and whoever wrote in the copied history, none of them in it.
pub fn forked(session: &mut Value) {
    if let Some(members) = session
        .pointer_mut("/people/members")
        .and_then(Value::as_object_mut)
    {
        members.retain(|_, member| member["role"] == OWNER || member["wrote"] == true);
        for member in members.values_mut() {
            if member["role"] != OWNER {
                member["state"] = json!(LEFT);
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

    fn join(session: &mut Value, user: &str, role: &str) -> bool {
        set_person(session, ANA, user, "Bob", role, JOINED)
    }

    #[test]
    fn others_count_while_in_or_once_they_wrote() {
        let mut session = json!({"id":"s"});
        assert!(!others_involved(&session));
        assert!(join(&mut session, "bob", PARTICIPANT));
        assert!(others_involved(&session));
        assert!(set_person(
            &mut session,
            ANA,
            "bob",
            "Bob",
            PARTICIPANT,
            LEFT
        ));
        assert!(!others_involved(&session));
        assert!(join(&mut session, "bob", PARTICIPANT));
        assert!(set_wrote(&mut session, "ana", "bob"));
        assert!(set_person(
            &mut session,
            ANA,
            "bob",
            "Bob",
            PARTICIPANT,
            REMOVED
        ));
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
        assert!(set_person(
            &mut session,
            ANA,
            "sam",
            "Bob",
            PARTICIPANT,
            LEFT
        ));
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
