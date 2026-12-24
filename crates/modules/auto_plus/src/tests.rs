use super::*;
use serde_json::{json, Value};

/// The cases the control project's replay script must answer the same way
/// (`vectors.json`, written with that script's copy of these rules).
fn vectors() -> Value {
    serde_json::from_str(include_str!("../vectors.json")).expect("vectors.json")
}

/// The tool a call is judged as: a `file_edit` with `locate` alone is a `file_read` (as the
/// engine's `tools::scout::judged_as`).
fn judged(name: &str, args: &Value) -> String {
    let edit = ["old_text", "new_text", "start_line", "end_line", "edits"];
    if name == "file_edit"
        && args.get("locate").is_some()
        && !edit.iter().any(|field| args.get(*field).is_some())
    {
        "file_read".to_owned()
    } else {
        name.to_owned()
    }
}

fn event_value(event: &Event) -> Value {
    match event {
        Event::WouldMoveUp {
            trigger,
            near,
            tool,
            class,
        } => json!(["would_move_up", trigger.as_str(), near, tool, class]),
        Event::WouldStop {
            trigger,
            reason,
            tool,
            class,
        } => json!(["would_stop", trigger.as_str(), reason, tool, class]),
        Event::WouldEnd {
            trigger,
            outcome,
            calls,
            tool,
        } => json!(["would_end", trigger.as_str(), outcome.as_str(), calls, tool]),
        Event::Dropped {
            trigger,
            reason,
            tool,
        } => json!(["dropped", trigger.as_str(), reason, tool]),
    }
}

fn summary(record: &Record) -> Value {
    let steps: serde_json::Map<String, Value> = record
        .steps
        .iter()
        .map(|(key, count)| (key.clone(), json!(count.n)))
        .collect();
    let mut errors: Vec<(u32, bool, String)> = record
        .errors
        .values()
        .map(|count| (count.n, count.near, count.class.clone()))
        .collect();
    errors.sort();
    let tasks: serde_json::Map<String, Value> = record
        .tasks
        .iter()
        .map(|(key, moves)| (key.clone(), json!([moves.moves, moves.stopped])))
        .collect();
    json!({"calls":record.calls,"steps":steps,"errors":errors,
        "due":record.due.as_ref().map(|due| due.trigger.as_str()),
        "shadow":record.shadow.as_ref().map(|window| window.step.clone()),"tasks":tasks})
}

fn settings_of(sequence: &Value) -> Settings {
    let mut value = serde_json::to_value(Settings::default()).unwrap();
    if let Some(changes) = sequence["settings"].as_object() {
        for (key, setting) in changes {
            value[key] = setting.clone();
        }
    }
    serde_json::from_value(value).unwrap()
}

/// Drive the record as the engine does: at each model call's start the task's request, the
/// step's decisions and the call itself; each result and job end as it comes.
fn run(sequence: &Value) -> (Vec<Value>, Value) {
    let settings = settings_of(sequence);
    let mut record = Record::default();
    let mut turn = Turn::default();
    let mut watch = Watch::default();
    let (mut task, mut now) = (String::new(), 0_u64);
    let mut events = Vec::new();
    for input in sequence["inputs"].as_array().unwrap() {
        match input[0].as_str().unwrap() {
            "step" => {
                task = input[1].as_str().unwrap().to_owned();
                now = input[2].as_u64().unwrap();
                let mut staged = Vec::new();
                if record.request.as_deref() != Some(task.as_str()) {
                    staged.push(Op::Request { key: task.clone() });
                }
                let (ops, step_events) = at_step(&record, &task, now, &settings);
                events.extend(step_events.iter().map(event_value));
                staged.extend(ops);
                let mut view = record.clone();
                apply(&mut view, &staged, &settings, now);
                watch = view.watch();
                turn.at(input[3].as_u64().unwrap());
                if watch.calls {
                    staged.push(Op::Call);
                }
                apply(&mut record, &staged, &settings, now);
            }
            "result" => {
                let (name, args, result) = (input[1].as_str().unwrap(), &input[2], &input[3]);
                let tool = judged(name, args);
                if let Some(op) = observe(&tool, args, result, &watch, &mut turn, &task) {
                    apply(&mut record, &[op], &settings, now);
                }
            }
            kind @ ("job" | "detached_job") => {
                let owner = if kind == "job" {
                    task.clone()
                } else {
                    input[3].as_str().unwrap().to_owned()
                };
                if let Some(op) = observe_job(&input[1], &input[2], &owner) {
                    apply(&mut record, &[op], &settings, now);
                }
            }
            other => panic!("unknown input {other}"),
        }
    }
    (events, summary(&record))
}

#[test]
fn normalizing_keeps_names_and_drops_what_changes_between_runs() {
    for case in vectors()["normalize"].as_array().unwrap() {
        assert_eq!(normalize(case[0].as_str().unwrap()), case[1], "{case}");
    }
}

#[test]
fn command_error_lines_follow_the_compiler_test_and_traceback_rules() {
    for case in vectors()["command_error_line"].as_array().unwrap() {
        let line = command_error_line(case[0].as_str().unwrap());
        assert_eq!(line.map_or(Value::Null, Value::from), case[1], "{case}");
    }
}

#[test]
fn results_count_with_their_step_error_and_signature() {
    for case in vectors()["results"].as_array().unwrap() {
        let (args, result) = (&case["args"], &case["result"]);
        let tool = judged(case["tool"].as_str().unwrap(), args);
        let counted = classify(&tool, args, result);
        let text = match &counted {
            None => Value::Null,
            Some(Counted::Failure(kind)) => json!(format!("failure:{kind}")),
            Some(Counted::Success) => json!("success"),
            Some(Counted::Held) => json!("held"),
        };
        assert_eq!(text, case["counted"], "{case}");
        assert_eq!(step_key(&tool, args), case["step"], "{case}");
        let action = args["action"].as_str().unwrap_or_default();
        let error = match &counted {
            Some(Counted::Failure(kind)) => error_of(&tool, action, kind, args, result)
                .map(|line| json!({"key":line.key,"exact":line.exact,"class":line.class})),
            _ => None,
        };
        assert_eq!(error.unwrap_or(Value::Null), case["error"], "{case}");
        assert_eq!(
            json!(signature(&tool, args, SIGNATURE)),
            case["sig"],
            "{case}"
        );
    }
}

#[test]
fn job_ends_count_only_test_and_compile_failures() {
    for case in vectors()["jobs"].as_array().unwrap() {
        let op = observe_job(&case["args"], &case["output"], "req:1");
        let op = op.map_or(Value::Null, |op| serde_json::to_value(op).unwrap());
        assert_eq!(op, case["op"], "{case}");
    }
}

#[test]
fn sequences_give_the_events_and_counts_the_replay_gives() {
    for sequence in vectors()["sequences"].as_array().unwrap() {
        let (events, record) = run(sequence);
        let name = &sequence["name"];
        assert_eq!(json!(events), sequence["events"], "{name}");
        assert_eq!(record, sequence["record"], "{name}");
    }
}

#[test]
fn settings_default_parse_and_refuse_unknown_or_out_of_range_values() {
    let defaults = Settings::default();
    assert_eq!(
        (
            defaults.step_failures,
            defaults.error_repeats,
            defaults.repeat_calls
        ),
        (3, 2, 20)
    );
    assert_eq!(
        (
            defaults.max_calls,
            defaults.moves_per_task,
            defaults.moves_per_hour
        ),
        (10, 2, 4)
    );
    assert!(defaults.shadow);
    assert_eq!(Settings::parse("{}"), Ok(defaults));
    let file = r#"{"schema_version":1,"step_failures":4,"error_repeats":3,"repeat_calls":30,
        "max_calls":12,"max_idle_minutes":30,"moves_per_task":1,"moves_per_hour":6,
        "shadow":false}"#;
    let parsed = Settings::parse(file).expect("valid file");
    assert_eq!(
        (parsed.step_failures, parsed.repeat_calls, parsed.shadow),
        (4, 30, false)
    );
    assert!(Settings::parse(r#"{"step_failures":3,"extra":1}"#).is_err());
    assert!(Settings::parse(r#"{"schema_version":2}"#).is_err());
    for bad in [
        r#"{"step_failures":1}"#,
        r#"{"error_repeats":11}"#,
        r#"{"repeat_calls":1}"#,
        r#"{"repeat_calls":201}"#,
        r#"{"max_calls":0}"#,
        r#"{"max_idle_minutes":4}"#,
        r#"{"moves_per_task":6}"#,
        r#"{"moves_per_hour":0}"#,
    ] {
        let refusal = Settings::parse(bad).expect_err(bad);
        let name = bad.split('"').nth(1).unwrap();
        assert!(refusal.contains(name), "{refusal}");
    }
}

#[test]
fn records_keep_unknown_fields_and_replace_unreadable_ones() {
    let (record, replaced) =
        Record::read(Some(json!({"schema_version":1,"future":{"x":1},"calls":3})));
    assert!(!replaced);
    assert_eq!(record.calls, 3);
    assert_eq!(record.to_value()["future"], json!({"x":1}));
    let (record, replaced) = Record::read(Some(json!({"steps":"not a map"})));
    assert!(replaced);
    assert_eq!(record, Record::default());
    assert_eq!(Record::read(None), (Record::default(), false));
    let ops = Op::list(&json!([{"op":"call"},{"op":"from_a_later_release"},{"op":"off"}]));
    assert_eq!(ops, [Op::Call, Op::Off]);
}

#[test]
fn counts_and_job_ids_stay_bounded() {
    let settings = Settings::default();
    let mut record = Record::default();
    for n in 0..40_u64 {
        let failure = Op::Failure {
            task: "req:1".into(),
            step: format!("shell||step {n}"),
            count_step: true,
            error: Some(Seen {
                key: format!("e{n}"),
                exact: format!("x{n}"),
                class: String::new(),
            }),
            sig: (0..40).collect(),
            job: Some(format!("job-{n}")),
        };
        apply(&mut record, &[failure], &settings, 1000 + n);
    }
    assert_eq!((record.steps.len(), record.errors.len()), (16, 16));
    assert_eq!(record.jobs.len(), 20);
    assert!(record
        .errors
        .values()
        .all(|count| count.sig.len() == SIGNATURE));
    // The newest are kept.
    assert!(record.steps.contains_key("shell||step 39"));
    // Counts end after `max_idle_minutes` without a failure.
    apply(&mut record, &[], &settings, 1039 + 3601);
    assert!(record.steps.is_empty() && record.errors.is_empty());
}

#[test]
fn a_counted_job_or_background_task_counts_once() {
    let settings = Settings::default();
    let mut record = Record::default();
    let failure = Op::Failure {
        task: "req:1".into(),
        step: "shell||make".into(),
        count_step: true,
        error: None,
        sig: Vec::new(),
        job: None,
    }
    .once_as("background-1");
    apply(&mut record, &[failure.clone(), failure], &settings, 100);
    assert_eq!(record.steps["shell||make"].n, 1);
    assert_eq!(Op::Call.once_as("x"), Op::Call);
}

#[test]
fn watch_lists_counted_and_open_steps_once_and_says_when_calls_count() {
    let mut record = Record::default();
    assert_eq!(record.watch(), Watch::default());
    record
        .steps
        .insert("shell||make".into(), StepCount { n: 1, at: 1 });
    assert!(
        !record.watch().calls,
        "a step count alone needs no call count"
    );
    record.errors.insert(
        "e1".into(),
        ErrorCount {
            n: 1,
            step: "python||code:abc".into(),
            sig: vec![1, 2],
            ..ErrorCount::default()
        },
    );
    record.shadow = Some(Window {
        step: "shell||make".into(),
        ..Window::default()
    });
    let watch = record.watch();
    assert_eq!(watch.steps, ["shell||make", "python||code:abc"]);
    assert_eq!(watch.tools, ["python"]);
    assert!(watch.calls);
}

fn marker() -> Marker {
    Marker {
        move_id: "m1".into(),
        revision: 7,
        task: "req:1".into(),
        step: "shell||cargo test".into(),
        trigger: Trigger::Step,
        since: 1000,
        calls: 0,
        last_call: 0,
        other: serde_json::Map::new(),
    }
}

#[test]
fn effective_on_needs_auto_at_the_moves_revision_and_an_eligible_requester() {
    let settings = Settings::default();
    let mut record = Record {
        on: Some(marker()),
        ..Record::default()
    };
    assert!(effective_on(&record, "auto", 7, 1100, &settings, true));
    assert!(!effective_on(&record, "ask", 7, 1100, &settings, true));
    assert!(!effective_on(&record, "auto", 8, 1100, &settings, true));
    assert!(!effective_on(&record, "auto", 7, 1100, &settings, false));
    assert!(!effective_on(
        &record,
        "auto",
        7,
        1000 + 3600,
        &settings,
        true
    ));
    record.leave_requested = Some("m1".into());
    assert!(!effective_on(&record, "auto", 7, 1100, &settings, true));
    record.leave_requested = None;
    if let Some(marker) = record.on.as_mut() {
        marker.calls = 10;
    }
    assert!(!effective_on(&record, "auto", 7, 1100, &settings, true));
}

#[test]
fn the_hourly_cap_counts_moves_up_in_the_last_sixty_minutes() {
    let settings = Settings {
        moves_per_hour: 2,
        ..Settings::default()
    };
    let mut record = Record {
        ups: vec![100, 200],
        ..Record::default()
    };
    assert!(!hour_allows(&record, &settings, 300));
    assert!(hour_allows(&record, &settings, 100 + 3600));
    record.ups = vec![100];
    assert!(hour_allows(&record, &settings, 300));
}
