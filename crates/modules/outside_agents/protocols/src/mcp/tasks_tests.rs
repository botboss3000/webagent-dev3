#![allow(clippy::unwrap_used)]
use super::*;

/// Every combination of what a client declares, for a visitor and a person with an account.
#[test]
fn a_link_becomes_a_question_only_where_it_was_declared_and_never_for_a_visitor_but_a_form_does() {
    for (tasks, url, visitor, account) in [
        (false, false, Told::Text, Told::Text),
        (false, true, Told::Text, Told::Question),
        (true, false, Told::Text, Told::Text),
        (true, true, Told::Text, Told::Question),
    ] {
        let declared = Declared {
            tasks,
            url,
            form: true,
        };
        assert_eq!(told(declared, false, false), visitor, "{declared:?}");
        assert_eq!(told(declared, true, false), account, "{declared:?}");
        for has_account in [false, true] {
            assert_eq!(
                told(declared, has_account, true),
                Told::Question,
                "{declared:?}"
            );
        }
    }
}

#[test]
fn a_client_with_tasks_waits_less() {
    let tasks = Declared {
        tasks: true,
        ..Declared::default()
    };
    assert_eq!(wait(tasks, 45), 10);
    assert_eq!(wait(tasks, 1), 1);
    assert_eq!(wait(Declared::default(), 45), 45);
}

#[test]
fn an_answer_counts_only_with_its_state_and_in_the_current_form() {
    let call = |form, params| Call {
        form,
        id: json!(1),
        method: "tools/call".into(),
        params,
        declared: Declared::default(),
        agent: None,
    };
    let current = |params| call(Form::Current, params);
    assert_eq!(again(&current(json!({}))), Ok(None));
    let responses = json!({"open-1":{"action":"accept"}});
    let sent = json!({"requestState":"r","inputResponses":responses});
    assert_eq!(again(&current(sent.clone())), Ok(Some(("r", &responses))));
    assert_eq!(again(&call(Form::Older, sent)), Ok(None));
    assert!(again(&current(json!({"requestState":"r"})))
        .unwrap()
        .is_some());
    for wrong in [
        json!({"inputResponses":{}}),
        json!({"requestState":7}),
        json!({"requestState":"r","inputResponses":[]}),
    ] {
        assert!(again(&current(wrong)).is_err());
    }
}

#[test]
fn a_task_has_the_fields_of_the_extension() {
    let stand = Stand {
        id: "r".into(),
        progress: Progress::Open,
        waiting: None,
        created_at: 0,
        changed_at: 1500,
    };
    let common = json!({"taskId":"r","createdAt":"1970-01-01T00:00:00.000Z",
        "lastUpdatedAt":"1970-01-01T00:00:01.500Z","ttlMs":null,"pollIntervalMs":5000});
    let with = |more: Value| {
        let mut task = common.clone();
        for (name, value) in more.as_object().unwrap() {
            task[name] = value.clone();
        }
        task
    };
    let new = with(json!({"resultType":"task","status":"working","statusMessage":WORKING}));
    assert_eq!(made(&stand, WORKING), Reply::Other(new));
    let answer = said("Done");
    assert_eq!(
        completed(&stand, &answer),
        with(json!({"status":"completed","result":answer.result()}))
    );
}
