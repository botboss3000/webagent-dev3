use super::*;
use serde_json::json;

fn facts(closing: &Value) -> CompletedFacts<'_> {
    CompletedFacts {
        helper: false,
        started: Started::Person,
        closing,
        closing_pending: &Value::Null,
        age: 100,
        ends_in_question: false,
        run_seconds: 120,
        since_own_message: None,
        finished_after: 60,
    }
}

/// A restart before the status call answered leaves only what code settled at publication.
#[test]
fn a_status_that_never_came_leaves_what_was_settled() {
    let none = Value::Null;
    let asked = json!({"flag":"needs_input","app_left":true});
    let mut facts = facts(&none);
    facts.run_seconds = 1;
    facts.closing_pending = &asked;
    facts.age = 74;
    assert_eq!(completed(&facts), Completed::Wait(5));
    facts.age = 75;
    assert_eq!(completed(&facts), Completed::Send(Outcome::Question));
    let open = json!({"flag":"incomplete","app_left":false});
    facts.closing_pending = &open;
    assert_eq!(
        completed(&facts),
        Completed::Send(Outcome::CouldNot { left_open: true })
    );
    // A recorded status wins over it.
    let done = json!({"flag":"done"});
    facts.closing_pending = &asked;
    facts.closing = &done;
    assert_eq!(completed(&facts), Completed::Drop("short"));
}

#[test]
fn completed_runs_follow_the_nine_rules_in_order() {
    let none = Value::Null;
    assert_eq!(
        completed(&facts(&none)),
        Completed::Send(Outcome::Finished { background: false })
    );
    // 1, 2: helper chats and helper approval notices.
    let mut helper = facts(&none);
    helper.helper = true;
    assert_eq!(completed(&helper), Completed::Drop("helper"));
    let mut notices = facts(&none);
    notices.started = Started::Background {
        helper_approvals_only: true,
    };
    assert_eq!(completed(&notices), Completed::Drop("helper"));
    // 3: the status is still asked for, until 75 seconds.
    let mut pending = facts(&none);
    let saved = json!({"flag":null,"app_left":false});
    pending.closing_pending = &saved;
    pending.age = 10;
    assert_eq!(completed(&pending), Completed::Wait(5));
    pending.age = 80;
    assert!(matches!(completed(&pending), Completed::Send(_)));
    // 4: a question, whatever the length; a plain "?" only without a model answer.
    let mut short = facts(&none);
    short.run_seconds = 1;
    short.ends_in_question = true;
    assert_eq!(completed(&short), Completed::Send(Outcome::Question));
    let answered = json!({"flag":"done"});
    let mut asked = facts(&answered);
    asked.ends_in_question = true;
    asked.run_seconds = 1;
    assert_eq!(completed(&asked), Completed::Drop("short"));
    // The model said "needs input" although code turned it into "waiting".
    let model_said = json!({"flag":"waiting","code_flag":true,"model_flag":"needs_input"});
    assert_eq!(
        completed(&facts(&model_said)),
        Completed::Send(Outcome::Question)
    );
    let form = json!({"flag":"needs_input","code_flag":true});
    assert_eq!(completed(&facts(&form)), Completed::Send(Outcome::Question));
    // 5: could not do it, or steps left open.
    let failed = json!({"flag":"failed"});
    assert_eq!(
        completed(&facts(&failed)),
        Completed::Send(Outcome::CouldNot { left_open: false })
    );
    let left = json!({"flag":"incomplete","code_flag":true});
    assert_eq!(
        completed(&facts(&left)),
        Completed::Send(Outcome::CouldNot { left_open: true })
    );
    // 6: the model itself says it will report again; code alone saying so does not count.
    let waiting = json!({"flag":"waiting"});
    assert_eq!(completed(&facts(&waiting)), Completed::Drop("waiting"));
    let code_waiting = json!({"flag":"waiting","code_flag":true});
    assert!(matches!(
        completed(&facts(&code_waiting)),
        Completed::Send(_)
    ));
    // A fallback flag is no model answer.
    let fallback = json!({"flag":"waiting","fallback":true});
    assert!(matches!(completed(&facts(&fallback)), Completed::Send(_)));
    // 7: started by another agent.
    let mut agent = facts(&none);
    agent.started = Started::Agent;
    assert_eq!(completed(&agent), Completed::Drop("agent"));
    // 8: reminders and scheduled tasks at any length; background updates by the person's
    // own last message.
    let mut reminder = facts(&none);
    reminder.run_seconds = 5;
    reminder.started = Started::Automation { reminder: true };
    assert_eq!(
        completed(&reminder),
        Completed::Send(Outcome::Scheduled { reminder: true })
    );
    let mut background = facts(&none);
    background.started = Started::Background {
        helper_approvals_only: false,
    };
    assert_eq!(completed(&background), Completed::Drop("short"));
    background.since_own_message = Some(61);
    assert_eq!(
        completed(&background),
        Completed::Send(Outcome::Finished { background: true })
    );
    // 9: too short.
    let mut quick = facts(&none);
    quick.run_seconds = 59;
    assert_eq!(completed(&quick), Completed::Drop("short"));
}

#[test]
fn outcomes_use_their_own_switch() {
    assert_eq!(Outcome::Question.switch(), Switch::NeedsYou);
    assert_eq!(
        Outcome::CouldNot { left_open: true }.switch(),
        Switch::Stopped
    );
    assert_eq!(
        Outcome::Finished { background: false }.switch(),
        Switch::Finished
    );
    assert_eq!(
        Outcome::Scheduled { reminder: false }.switch(),
        Switch::Scheduled
    );
}

fn at(event_at: i64, now: i64) -> WaitFacts {
    WaitFacts {
        event_at,
        now,
        needs_you: false,
        background: false,
        limit: false,
        last_look: None,
        elsewhere: None,
        last_at_place: None,
    }
}

#[test]
fn only_a_look_after_the_event_counts_as_seen() {
    let mut before = at(1_000, 1_001);
    before.last_look = Some(995);
    assert_eq!(wait(&before), Wait::Until(1_020));
    before.now = 1_020;
    assert_eq!(wait(&before), Wait::Send);
    let mut after = at(1_000, 1_010);
    after.last_look = Some(1_005);
    assert_eq!(wait(&after), Wait::Seen);
    // Within three seconds of the event it only delays.
    after.last_look = Some(1_002);
    assert_eq!(wait(&after), Wait::Until(1_020));
}

#[test]
fn a_seen_approval_is_reminded_of_once_after_fifteen_minutes() {
    let mut seen = at(1_000, 1_010);
    seen.needs_you = true;
    seen.last_look = Some(1_005);
    assert_eq!(wait(&seen), Wait::Until(1_900));
    seen.now = 1_900;
    assert_eq!(wait(&seen), Wait::Remind);
    // Looking right then: five minutes more, then the reminder goes anyway.
    seen.last_look = Some(1_890);
    assert_eq!(wait(&seen), Wait::Until(2_200));
    seen.now = 2_200;
    assert_eq!(wait(&seen), Wait::Remind);
}

#[test]
fn activity_elsewhere_background_and_limits_delay() {
    let mut elsewhere = at(1_000, 1_001);
    elsewhere.elsewhere = Some(990);
    assert_eq!(wait(&elsewhere), Wait::Until(1_300));
    elsewhere.needs_you = true;
    assert_eq!(wait(&elsewhere), Wait::Until(1_060));
    let mut background = at(1_000, 1_001);
    background.background = true;
    assert_eq!(wait(&background), Wait::Until(1_120));
    background.last_at_place = Some(900);
    assert_eq!(wait(&background), Wait::Until(1_500));
    let mut limit = at(1_000, 1_200);
    limit.limit = true;
    assert_eq!(wait(&limit), Wait::Send);
}

#[test]
fn first_lines_are_plain_text() {
    assert_eq!(
        first_line("\n\n## **Here** are `three` flights\nmore"),
        "Here are three flights"
    );
    assert_eq!(first_line("<b>Bold</b> \u{202e}text\u{7}"), "Bold text");
    assert_eq!(first_line(""), "");
    assert_eq!(
        question_line("I found two.\nWhich hotel should I book?\nThanks"),
        "Which hotel should I book?"
    );
    assert_eq!(question_line("No question here"), "No question here");
    assert!(ends_in_question("Shall I?\n\n"));
    assert!(!ends_in_question("Shall I?\nDone."));
}

#[test]
fn texts_name_the_event_and_never_arguments() {
    assert_eq!(tool_words("send_email"), "Send email");
    assert_eq!(tool_words("mail.send-now"), "Send now");
    assert_eq!(tool_words(""), "An action");
    assert_eq!(
        body(Text::Approval {
            tool: "Send email",
            line: "Draft ready."
        }),
        "Needs your approval: Send email. Draft ready."
    );
    assert_eq!(
        body(Text::Reminder { tool: "Send email" }),
        "Still needs your approval: Send email."
    );
    assert_eq!(
        body(Text::Decision { tool: "Send email" }),
        "Please check: it is not known whether 'Send email' went through."
    );
    assert_eq!(
        body(Text::Completed {
            outcome: Outcome::Scheduled { reminder: true },
            line: "Time to take your medicine."
        }),
        "Reminder: Time to take your medicine."
    );
    let titles: Vec<String> = ["A", "B", "C", "D"].map(String::from).to_vec();
    assert_eq!(
        body(Text::Limited {
            daily: true,
            titles: &titles,
            by_hand: &[],
        }),
        "Daily usage limit reached. 4 chats continue by themselves: A, B, C and 1 more."
    );
    // A participant's run in someone else's shared chat is not continued by itself.
    assert_eq!(
        body(Text::Limited {
            daily: true,
            titles: &titles[..1],
            by_hand: &titles[1..2],
        }),
        "Daily usage limit reached. 1 chat continues by itself: A. 1 chat waits until you \
         continue it: B."
    );
    assert_eq!(
        body(Text::Limited {
            daily: false,
            titles: &[],
            by_hand: &titles[..2],
        }),
        "The model's usage limit is reached. 2 chats wait until you continue them: A and B."
    );
    assert_eq!(
        body(Text::Resumed {
            titles: &titles[..2],
            limit: true,
        }),
        "2 chats continued by themselves after the usage limit: A and B."
    );
    assert_eq!(
        body(Text::Resumed {
            titles: &titles[..1],
            limit: false,
        }),
        "1 chat continued by itself: A."
    );
    for (count, sentence, text) in [
        (1, Some("Add credit."), "A: Add credit."),
        (
            2,
            Some("Add credit."),
            "2 chats are paused: A and B. Add credit.",
        ),
        (
            2,
            None,
            "2 chats are paused: A and B. Open them to see why.",
        ),
    ] {
        let titles = &titles[..count];
        assert_eq!(body(Text::Waiting { titles, sentence }), text);
    }
    for (reminder, text) in [
        (false, "Someone in a chat asks for a person."),
        (true, "Someone in a chat is still waiting for a person."),
    ] {
        assert_eq!(body(Text::Help { reminder }), text);
    }
    assert_eq!(
        body(Text::ModelProblem { name: "Beam" }),
        "Model problem: Beam is not working."
    );
    assert_eq!(names(&titles[..3]), "A, B and C");
    assert_eq!(names(&titles[..1]), "A");
}

#[test]
fn a_notification_says_all_of_an_approval_or_leaves_it_to_the_app() {
    let call = json!({"name":"send_email","arguments":{"to":"a@b.example","copy":"","count":2},
        "guard":null,"guard_hold":false});
    assert_eq!(
        whole_approval(&call).unwrap(),
        "Approve Send email? copy: (empty), count: 2, to: a@b.example"
    );
    for (field, value) in [
        ("repeat_of", json!("c1")),
        ("guard", json!({"passed": true})),
        ("guard_hold", json!(true)),
        ("automation_tools", json!([])),
        ("arguments", Value::Null),
        ("arguments", json!({"text": "x".repeat(150)})),
        ("arguments", json!({"text": "two\nlines"})),
        ("arguments", json!({"text": "turned\u{202e}round"})),
        ("name", json!("set_execution_mode")),
    ] {
        let mut other = call.clone();
        other[field] = value;
        assert_eq!(whole_approval(&other), None, "{field}");
    }
}

#[test]
fn several_of_one_agent_are_counted() {
    assert_eq!(
        together("finished", 3, "Bank import", "Finished: 12 rows."),
        "Finished 3 tasks. Newest: Bank import. Finished: 12 rows."
    );
    assert!(together("failed", 2, "a", "b").starts_with("2 tasks stopped or paused."));
}
