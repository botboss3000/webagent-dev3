//! Where a chat keeps its tool-result list between runs (`tool_result_projection`: the origins
//! and duplicate-result assignments of every tool output since the last compaction, #503).
//!
//! A run save keeps it in a record of its own, `session_projection:{sid}`, which the session
//! record names by [`MARK`] (the list's revision and digest). The session record is read, copied
//! and rewritten at every model step, so a list that grows with each tool output does not belong
//! in it. A chat saved by an earlier release still has the list in the session record's field,
//! until its next change. Never both: the field wins where both are found,
//! and a record the mark does not name counts as absent; the run then starts a new list from
//! the stored tool results, as a chat without one does.
use crate::ports::Journal;
use anyhow::Result;
use serde_json::{json, Value};

/// The list's field, in a run, in a session record and in the record of its own.
pub const FIELD: &str = "tool_result_projection";
/// The session record's field naming the current `session_projection:{sid}`.
pub const MARK: &str = "tool_result_projection_mark";

pub fn record_key(sid: &str) -> String {
    format!("session_projection:{sid}")
}

/// The mark of `list`.
pub fn mark(list: &Value) -> Value {
    json!({"revision":list["revision"].as_u64().unwrap_or(0),"digest":crate::digest(list)})
}

/// The record of its own of chat `sid`'s `list`, under `mark`.
pub fn record(sid: &str, list: &Value, mark: &Value) -> Value {
    json!({"session_id":sid,FIELD:list,MARK:mark})
}

/// Whether `session` keeps its list in the record of its own.
pub fn has_record(session: &Value) -> bool {
    !session[FIELD].is_object() && session[MARK].is_object()
}

/// The list `session` keeps, from its field or from `record` when the mark names it.
pub fn kept<'a>(session: &'a Value, record: Option<&'a Value>) -> Option<&'a Value> {
    if has_record(session) {
        return record
            .filter(|record| record[MARK] == session[MARK])
            .map(|record| &record[FIELD])
            .filter(|list| list.is_object());
    }
    Some(&session[FIELD]).filter(|list| list.is_object())
}

/// The list chat `sid` keeps now. The session record and the list's own record are two reads, so
/// another run of the chat may save between them: when the record is not the one the mark names,
/// both are read again until the mark stands still. Only then is the list really missing (damage;
/// no writer leaves that): the new list goes on from the mark's revision, so it can be saved.
pub async fn read(journal: &impl Journal, sid: &str) -> Result<Option<Value>> {
    let mut missed = Value::Null;
    loop {
        let session = journal.document_shared(&format!("session:{sid}")).await?;
        let session = session.as_deref().unwrap_or(&Value::Null);
        let record = if has_record(session) {
            journal.document(&record_key(sid)).await?
        } else {
            None
        };
        let list = kept(session, record.as_ref()).cloned();
        if list.is_some() || !has_record(session) {
            return Ok(list);
        }
        if session[MARK] == missed {
            return Ok(Some(json!({"revision":missed["revision"]})));
        }
        missed = session[MARK].clone();
    }
}

/// The mark under which a run save must store `list` as the session's: `None` when it is the
/// kept one or older. Needs no read of the record of its own.
pub fn next_mark(list: &Value, session: &Value) -> Option<Value> {
    let own = has_record(session);
    let stored = &session[if own { MARK } else { FIELD }];
    if list["revision"].as_u64().unwrap_or(0) < stored["revision"].as_u64().unwrap_or(0)
        || (!own && stored == list)
    {
        return None;
    }
    let next = mark(list);
    (!own || *stored != next).then_some(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(revision: u64, origin: &str) -> Value {
        json!({"revision":revision,"origins":{origin:{"run_id":"r"}}})
    }

    #[test]
    fn the_list_is_read_from_the_field_or_the_record_the_mark_names() {
        let (old, new) = (list(1, "a"), list(2, "b"));
        let record = json!({FIELD:new,MARK:mark(&new)});
        let moved = json!({MARK:mark(&new)});
        assert_eq!(kept(&moved, Some(&record)), Some(&new));
        assert_eq!(kept(&moved, None), None);
        // A record of another list is not this chat's.
        assert_eq!(kept(&json!({MARK:mark(&old)}), Some(&record)), None);
        // The field wins, and without a mark the record counts for nothing (after an undo).
        assert_eq!(
            kept(&json!({FIELD:old,MARK:mark(&new)}), Some(&record)),
            Some(&old)
        );
        assert_eq!(kept(&json!({FIELD:Value::Null}), Some(&record)), None);
        assert_eq!(kept(&json!({}), Some(&record)), None);
    }

    /// Answers each read with the next stored document, as if another run saved in between.
    struct Saves(std::sync::Mutex<std::collections::VecDeque<(&'static str, Option<Value>)>>);

    impl Journal for Saves {
        async fn run<'a>(&'a self, _: &'a str) -> Result<Value> {
            unreachable!()
        }
        async fn document<'a>(&'a self, key: &'a str) -> Result<Option<Value>> {
            let (expected, value) = self.0.lock().unwrap().pop_front().unwrap();
            assert_eq!(key, expected);
            Ok(value)
        }
        async fn tool_result<'a>(
            &'a self,
            _: &'a str,
            _: &'a str,
            _: &'a str,
        ) -> Result<Option<Value>> {
            unreachable!()
        }
        async fn tool_result_origin<'a>(
            &'a self,
            _: &'a str,
            _: &'a str,
        ) -> Result<Option<(String, Value)>> {
            unreachable!()
        }
        async fn tool_call_record<'a>(
            &'a self,
            _: &'a str,
            _: &'a str,
            _: &'a str,
        ) -> Result<Option<Value>> {
            unreachable!()
        }
    }

    #[tokio::test]
    async fn a_save_between_the_two_reads_does_not_lose_the_list() {
        const SESSION: &str = "session:s";
        const RECORD: &str = "session_projection:s";
        let (old, new) = (list(1, "a"), list(2, "b"));
        let named = |list: &Value| Some(json!({MARK:mark(list)}));
        let record = |list: &Value| Some(json!({FIELD:list,MARK:mark(list)}));
        for (reads, expected) in [
            // The record was replaced; it moved back into the session record; it is missing.
            (
                vec![
                    (SESSION, named(&old)),
                    (RECORD, record(&new)),
                    (SESSION, named(&new)),
                    (RECORD, record(&new)),
                ],
                Some(new.clone()),
            ),
            (
                vec![
                    (SESSION, named(&old)),
                    (RECORD, None),
                    (SESSION, Some(json!({FIELD:new}))),
                ],
                Some(new.clone()),
            ),
            (
                vec![
                    (SESSION, named(&old)),
                    (RECORD, None),
                    (SESSION, named(&old)),
                    (RECORD, None),
                ],
                Some(json!({"revision":1})),
            ),
        ] {
            let journal = Saves(std::sync::Mutex::new(reads.into()));
            assert_eq!(read(&journal, "s").await.unwrap(), expected);
            assert!(journal.0.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn a_list_is_stored_when_it_differs_and_is_not_older() {
        let stored = list(2, "a");
        for session in [json!({FIELD:stored}), json!({MARK:mark(&stored)})] {
            assert!(next_mark(&stored, &session).is_none(), "the same list");
            assert!(next_mark(&list(3, "a"), &session).is_some());
            assert!(next_mark(&list(1, "b"), &session).is_none(), "an older one");
            // A new tool output joins the list before its revision moves.
            assert!(next_mark(&list(2, "b"), &session).is_some());
        }
        assert!(next_mark(&stored, &json!({})).is_some());
        assert!(next_mark(&stored, &json!({FIELD:Value::Null})).is_some());
    }
}
