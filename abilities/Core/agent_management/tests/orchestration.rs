//! Orchestration tests covering several tools and the shared turn and relation helpers.
use super::*;

#[test]
fn start_tools_run_through_messaging_and_queue_ids_are_route_safe() {
    for name in [
        "start_spawn",
        "start_session",
        "delegate_to_agent",
        "message_session",
    ] {
        assert!(TOOLS.contains(&name) && !owns(name));
    }
    assert!(TOOLS.iter().filter(|name| owns(name)).count() == 7);
    assert!(stop_session::valid_queue_id("queued-1_A"));
    assert!(!stop_session::valid_queue_id("a/b"));
    assert!(!stop_session::valid_queue_id(&"a".repeat(129)));
}

#[test]
fn targeting_the_current_session_returns_a_readable_refusal() {
    let refusal = own_session_refusal("s1", "s1", "read_session").unwrap();
    assert_eq!(refusal["status"], "failed");
    assert!(refusal["output"]
        .as_str()
        .unwrap()
        .contains("search_this_session"));
    assert!(own_session_refusal("s1", "s2", "read_session").is_none());
}

#[test]
fn turns_pair_tool_results_and_clip_items() {
    let long = "x".repeat(300);
    let items = vec![
        (
            1,
            "r".into(),
            json!({"type":"message","role":"user","content":"hi"}),
        ),
        (
            2,
            "r".into(),
            json!({"type":"function_call","call_id":"c","name":"file_read","arguments":long}),
        ),
        (
            3,
            "r".into(),
            json!({"type":"function_call_output","call_id":"c","output":"done"}),
        ),
        (4, "r".into(), json!({"type":"reasoning"})),
        (
            5,
            "r".into(),
            json!({"type":"message","role":"assistant","content":[{"text":"ok"}]}),
        ),
    ];
    let turns = turns(&items, read_session::BRIEF_CHARS);
    assert_eq!(turns.len(), 3);
    assert_eq!(turns[0]["kind"], "user");
    assert_eq!(turns[1]["result"], "done");
    assert!(turns[1]["arguments"].as_str().unwrap().ends_with("[cut]"));
    assert_eq!(
        turns[2],
        json!({"turn":3,"run_id":"r","kind":"agent","text":"ok"})
    );
}

#[test]
fn messages_view_keeps_only_user_and_agent_turns_with_their_numbers() {
    let items = vec![
        (
            1,
            "r".into(),
            json!({"type":"message","role":"user","content":"what did I ask"}),
        ),
        (
            2,
            "r".into(),
            json!({"type":"function_call","call_id":"c","name":"file_read","arguments":"{}"}),
        ),
        (
            3,
            "r".into(),
            json!({"type":"function_call_output","call_id":"c","output":"done"}),
        ),
        (
            4,
            "r".into(),
            json!({"type":"message","role":"assistant","content":[{"text":"answer"}]}),
        ),
    ];
    let all = turns(&items, 4000);
    let args: Args = serde_json::from_value(json!({})).unwrap();
    let (messages, first, to) = read_session::window(&all, &args, true).unwrap();
    let numbers: Vec<_> = messages.iter().map(|t| t["turn"].clone()).collect();
    assert_eq!(numbers, vec![json!(1), json!(3)]);
    assert_eq!((first, to), (1, 3));
    let (every, _, _) = read_session::window(&all, &args, false).unwrap();
    assert_eq!(every.len(), 3);
}

#[test]
fn user_chat_messages_open_the_run_they_started() {
    let items = vec![
        (
            1,
            "r1".into(),
            json!({"type":"function_call","call_id":"c","name":"file_read","arguments":"{}"}),
        ),
        (
            2,
            "r1".into(),
            json!({"type":"message","role":"assistant","content":"read it"}),
        ),
        (
            3,
            "r2".into(),
            json!({"type":"message","role":"user","content":"already recorded"}),
        ),
    ];
    let rows = vec![
        json!({"seq":1,"role":"user","run_id":"r1","content":"remove the warnings"}),
        json!({"seq":2,"role":"assistant","run_id":"r1","content":"read it"}),
        json!({"seq":3,"role":"excluded","run_id":"r1","content":null}),
        json!({"seq":4,"role":"user","run_id":"r2","content":"already recorded"}),
    ];
    let all = turns(&with_user_messages(items, &rows), 4000);
    let kinds: Vec<_> = all.iter().map(|t| t["kind"].clone()).collect();
    assert_eq!(
        kinds,
        vec![json!("user"), json!("tool"), json!("agent"), json!("user")]
    );
    assert_eq!(all[0]["text"], "remove the warnings");
    assert_eq!(all[3]["text"], "already recorded");
}

#[test]
fn a_chat_is_shared_once_somebody_joined_it_or_staff_came_in() {
    let joined = HashSet::from(["s1".to_owned()]);
    assert!(shared(&json!({"id":"s1"}), &joined));
    assert!(!shared(&json!({"id":"s2"}), &joined));
    assert!(!shared(&json!({"id":"s2","operator_joined":{}}), &joined));
    assert!(shared(
        &json!({"id":"s2","operator_joined":{"staff":true}}),
        &joined
    ));
}

#[test]
fn relation_names_spawns_and_started_sessions() {
    assert_eq!(
        relation("p", &json!({"parent_session_id":"p"})),
        Some("spawn")
    );
    assert_eq!(
        relation("p", &json!({"started_by_session_id":"p"})),
        Some("started_here")
    );
    assert_eq!(relation("p", &json!({"parent_session_id":"q"})), None);
}
