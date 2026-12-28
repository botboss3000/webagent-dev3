#![allow(clippy::unwrap_used)]
use super::*;
use webagent_outside_agents::{Basis, ClientFacts};

fn connection() -> Connection {
    Connection {
        id: "c".into(),
        line_id: "line".into(),
        user_id: "admin".into(),
        agent_id: "helper".into(),
        way: Way::A2a,
        created_at: 0,
        expires_at: 1,
        last_used_at: None,
        unused_after: None,
        ended: None,
        resource: String::new(),
        client: ClientFacts {
            client_id: String::new(),
            name: "Claude".into(),
            host: String::new(),
            return_host: String::new(),
            checked: false,
        },
        basis: Basis {
            generation: String::new(),
            level: String::new(),
            administrator: false,
        },
    }
}

#[test]
fn only_a_visible_chat_of_the_same_line_and_way_is_ones_own() {
    let chat = json!({"status":"active","agent_id":"helper","outside_agent":
        {"name":"Claude","way":"a2a","connection_id":"an earlier one","line_id":"line"}});
    let own = |change: fn(&mut Value)| {
        let mut chat = chat.clone();
        change(&mut chat);
        own_chat(&chat, &connection())
    };
    assert!(own(|_| {}));
    assert!(!own(
        |chat| chat["outside_agent"]["line_id"] = json!("other")
    ));
    assert!(!own(
        |chat| chat["outside_agent"]["way"] = json!("mcp_agent")
    ));
    assert!(!own(|chat| chat["outside_agent"] = Value::Null));
    assert!(!own(|chat| chat["agent_id"] = json!("other")));
    assert!(!own(|chat| chat["status"] = json!("archived")));
    assert!(!own(|chat| chat["designer_hidden"] = json!(true)));
    assert!(!own(|chat| chat["module_silent"] = json!(true)));
}

#[test]
fn an_ended_run_gives_its_state() {
    for (status, stopped_by, state) in [
        ("completed", None, State::Completed),
        ("cancelled", Some("user"), State::Cancelled),
        ("stopped", Some("user"), State::Cancelled),
        ("stopped", None, State::Failed),
        ("paused", None, State::Failed),
        ("failed", None, State::Failed),
    ] {
        let look = ended(json!({"status":status,"stopped_by":stopped_by}));
        assert_eq!(look.state, state, "{status}");
        assert!(look.run.is_some());
    }
}
