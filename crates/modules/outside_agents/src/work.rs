//! The marks that tie work to the outside agent that caused it. Only the server writes them.
use crate::Connection;
use serde_json::{json, Value};

/// The mark (`run.outside`) of a run that goes on for `connection` without being asked by it:
/// one that a notice or an automation starts.
#[must_use]
pub fn child_of(connection: &Connection) -> Value {
    json!({"kind":"child","connection_id":connection.id,"line_id":connection.line_id,
        "way":connection.way.as_str(),"client_name":connection.client.name,
        "client_host":connection.client.host})
}

/// The mark of work that a run marked `outside` causes: a sub-agent, an opened chat, a message
/// to another chat, an automation. Null for the person's own run.
#[must_use]
pub fn child(outside: &Value) -> Value {
    if outside.is_null() {
        return Value::Null;
    }
    json!({"kind":"child","connection_id":outside["connection_id"],"line_id":outside["line_id"],
        "way":outside["way"],"client_name":outside["client_name"],
        "client_host":outside["client_host"]})
}

/// What a chat opened by a run marked `outside` keeps (`session.outside_origin`), so that a run
/// a notice starts there later is marked too. Null for the person's own run.
#[must_use]
pub fn origin(outside: &Value) -> Value {
    if outside.is_null() {
        return Value::Null;
    }
    json!({"connection_id":outside["connection_id"],"line_id":outside["line_id"],
        "way":outside["way"],"name":outside["client_name"]})
}

/// The connection behind chat `session`, when an outside agent asks there or its work opened it.
#[must_use]
pub fn connection_of_chat(session: &Value) -> Option<&str> {
    ["outside_agent", "outside_origin"]
        .into_iter()
        .find_map(|field| session[field]["connection_id"].as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_keeps_the_connection_and_the_persons_own_work_stays_unmarked() {
        let ask = json!({"kind":"ask","connection_id":"c","line_id":"l","way":"a2a",
            "client_name":"Claude","client_host":"claude.ai","answers":"task"});
        let mark = child(&ask);
        assert_eq!(
            mark,
            json!({"kind":"child","connection_id":"c","line_id":"l","way":"a2a",
                "client_name":"Claude","client_host":"claude.ai"})
        );
        assert_eq!(child(&mark), mark);
        assert_eq!(
            origin(&mark),
            json!({"connection_id":"c","line_id":"l","way":"a2a","name":"Claude"})
        );
        assert!(child(&Value::Null).is_null() && origin(&Value::Null).is_null());
        for field in ["outside_agent", "outside_origin"] {
            let chat = json!({field:{"connection_id":"c"}});
            assert_eq!(connection_of_chat(&chat), Some("c"));
        }
        assert_eq!(connection_of_chat(&json!({"title":"Mine"})), None);
    }
}
