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

#[test]
fn what_is_new_starts_after_a_position_and_a_result_brings_its_call_again() {
    let say = |seq: i64, text: &str| {
        let item = json!({"type":"message","role":"assistant","content":text});
        (seq, "r".to_owned(), item)
    };
    let call = json!({"type":"function_call","call_id":"c","name":"file_read","arguments":"{}"});
    let mut items = vec![say(3, "one"), (5, "r".into(), call)];
    let new = |items: &[(i64, String, Value)], after: i64, messages: bool| {
        let (all, steps) = turn_steps(items, 4000);
        assert_eq!(all, turns(items, 4000));
        read_session::newer(all, &steps, after, messages).unwrap()
    };
    let numbers = |turns: &[Value]| -> Vec<u64> {
        turns.iter().map(|t| t["turn"].as_u64().unwrap()).collect()
    };
    assert_eq!(numbers(&new(&items, 0, false).0), [1, 2]);
    assert_eq!(numbers(&new(&items, 3, false).0), [2]);
    assert!(new(&items, 5, false).0.is_empty());

    let result = json!({"type":"function_call_output","call_id":"c","output":"done"});
    items.push((8, "r".into(), result));
    items.push(say(9, "two"));
    let (fresh, left_out) = new(&items, 5, false);
    assert_eq!(numbers(&fresh), [2, 3]);
    assert_eq!(
        (&fresh[0]["result"], left_out),
        (&json!("done"), Value::Null)
    );
    assert_eq!(numbers(&new(&items, 5, true).0), [3]);
    assert!(new(&items, 9, false).0.is_empty());

    // What does not fit is named, so nothing goes missing unsaid.
    let many: Vec<_> = (1..=20).map(|seq| say(seq, &"x".repeat(3000))).collect();
    let (fresh, left_out) = new(&many, 0, false);
    let first = numbers(&fresh)[0];
    assert!(first > 1 && numbers(&fresh).last() == Some(&20));
    assert_eq!(left_out, json!({"from":1,"to":first - 1}));
}

#[test]
fn a_position_that_no_answer_gave_is_refused() {
    assert_eq!(read_session::step_of("12.idle").unwrap(), 12);
    for made_up in ["", "12", "x.idle", "-1.idle", ".idle"] {
        assert!(read_session::step_of(made_up).is_err(), "{made_up}");
    }
}

#[test]
fn a_message_that_joined_a_run_is_a_turn_of_its_own() {
    let call = json!({"type":"function_call","call_id":"c","name":"file_read","arguments":"{}"});
    let joined = format!("{JOINED_BEFORE}stop that{JOINED_AFTER}");
    let hint = json!({"role":"user","content":"publish now"});
    let mut items = vec![
        (4, "r".into(), json!({"role":"user","content":"go\n[page]"})),
        (5, "r".into(), call),
        (6, "r".into(), hint),
        (7, "r".into(), json!({"role":"user","content":joined})),
    ];
    show_queued(&mut items, &[7]);
    let rows = vec![
        json!({"seq":1,"role":"user","run_id":"r","content":"go"}),
        json!({"seq":2,"role":"user","run_id":"its-own-id","content":"stop that"}),
    ];
    let (all, steps) = turn_steps(&with_user_messages(items, &rows), 4000);
    let texts: Vec<_> = all
        .iter()
        .filter(|t| t["kind"] == "user")
        .map(|t| t["text"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(texts, ["go", "stop that"]);
    let (fresh, _) = read_session::newer(all, &steps, 5, false).unwrap();
    assert_eq!(fresh.len(), 1);
    assert_eq!(fresh[0]["text"], "stop that");
}
