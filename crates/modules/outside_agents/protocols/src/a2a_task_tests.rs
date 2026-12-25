#![allow(clippy::unwrap_used)]
use super::*;
use webagent_person_requests::requests::Waiting;

/// An ask in chat `chat` that stands at `state`.
pub(crate) fn ask(state: State) -> Ask {
    Ask {
        id: "ask".into(),
        chat: Some("chat".into()),
        state,
        reason: None,
        text: None,
        files: Vec::new(),
        uncertain: false,
        joined: false,
        waiting: None,
        created_at: 0,
        state_at: 1_500,
    }
}

fn says(ask: &Ask) -> String {
    status(ask)["message"]["parts"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn every_state_has_its_a2a_name_and_none_asks_the_caller_for_input() {
    for (state, name, speaks) in [
        (State::Submitted, "SUBMITTED", false),
        (State::Working, "WORKING", false),
        (State::Waiting, "AUTH_REQUIRED", true),
        (State::Completed, "COMPLETED", false),
        (State::Failed, "FAILED", true),
        (State::Cancelled, "CANCELED", true),
        (State::Rejected, "REJECTED", true),
    ] {
        let ask = ask(state);
        let status = status(&ask);
        assert_eq!(status["state"], format!("TASK_STATE_{name}"));
        assert_eq!(status["timestamp"], "1970-01-01T00:00:01.500Z");
        assert_eq!(!says(&ask).is_empty(), speaks, "{name}");
        assert_eq!(status.get("message").is_some(), speaks, "{name}");
    }
}

#[test]
fn a_waiting_task_names_the_need_and_an_uncertain_write_is_told() {
    let mut waiting = ask(State::Waiting);
    waiting.waiting = Some(Waiting {
        id: "secret-request-id".into(),
        kind: "approval".into(),
        need: "Allow the agent to send a mail.".into(),
        expires_at: None,
    });
    let text = says(&waiting);
    assert!(text.contains("Allow the agent to send a mail.") && text.contains("GetTask"));
    assert!(!status(&waiting).to_string().contains("secret-request-id"));

    let mut unsure = ask(State::Working);
    unsure.uncertain = true;
    assert!(says(&unsure).contains("cannot tell whether an action took effect"));
}

#[test]
fn a_page_token_finds_its_place_and_nonsense_does_not() {
    let after = (1_234, "ask:1".to_owned());
    assert_eq!(place(&token(&after)), Some(after));
    for wrong in ["", "%%%", "YWJj"] {
        assert_eq!(place(wrong), None, "{wrong}");
    }
}

#[test]
fn an_unknown_state_is_no_filter() {
    assert_eq!(
        state_named("TASK_STATE_CANCELED").unwrap(),
        Some(State::Cancelled)
    );
    assert_eq!(state_named("TASK_STATE_UNSPECIFIED").unwrap(), None);
    assert!(state_named("cancelled").is_err());
}
