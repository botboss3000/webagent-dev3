use super::*;
use serde_json::{json, Value};

fn keys(run: &mut Value, name: &str, args: Value, result: Value) -> Vec<String> {
    run["pending"] = json!({"name":name,"arguments":args.to_string(),"call_id":"c9"});
    events(run, &result)
        .iter()
        .filter_map(|event| event["key"].as_str().map(str::to_owned))
        .collect()
}

fn on() -> Settings {
    Settings::from_value(&json!({"enabled":true}))
}

/// Refusals name their error kind; corrected calls, cut results, paging, rereads and a shell
/// command's own exit code are measurements, not friction.
#[test]
fn refusals_are_keys_and_measurements_are_not() {
    let mut run = json!({});
    for kind in [
        "invalid_arguments",
        "not_found",
        "missing_argument",
        "denied",
        "broker_rejected",
        "own_session",
    ] {
        let refused = json!({"status":"rejected","error_kind":kind});
        assert_eq!(
            keys(&mut run, "file_read", json!({}), refused),
            [format!("file_read: {kind}")]
        );
    }
    for result in [
        json!({"status":"success","corrections":["limit clamped"]}),
        json!({"status":"success","output":{"corrections":["glob braces expanded"]}}),
        json!({"status":"success","output":{"context_truncated":true}}),
        json!({"status":"success","truncated":true}),
    ] {
        assert!(keys(&mut run, "file_read", json!({"path":"a.rs"}), result).is_empty());
    }
    for offset in [1, 100, 200, 300] {
        let page = json!({"status":"success","truncated":true,"next_offset":offset + 100});
        let args = json!({"path":"a.rs","offset":offset});
        assert!(keys(&mut run, "file_read", args, page).is_empty());
    }
    let exit = json!({"status":"failed","exit_code":1,"output":"no match"});
    assert!(keys(&mut run, "shell", json!({}), exit.clone()).is_empty());
    assert_eq!(
        keys(&mut run, "python", json!({}), exit),
        ["python: failed"]
    );
    let killed = json!({"status":"failed","error_kind":"outcome_unknown"});
    assert_eq!(
        keys(&mut run, "shell", json!({}), killed),
        ["shell: outcome_unknown"]
    );
}

/// Names, paths and nested argument keys a refusal repeats never reach its cause, and an
/// outside server's text gives none.
#[test]
fn causes_hold_no_argument_values() {
    let mut run = json!({});
    // The refusal text comes in `error`: `output` is never read for a cause (#462 rule).
    let mut cause = |name: &str, args: Value, error: &str| {
        run["pending"] = json!({"name":name,"arguments":args.to_string(),"call_id":"c1"});
        let noted = events(&mut run, &json!({"status":"error","error":error}));
        noted[0]["cause"].as_str().unwrap().to_owned()
    };
    assert_eq!(
        cause(
            "script_run",
            json!({"name":"payroll-layoffs","arguments":{"salary":"x"}}),
            "No script named payroll-layoffs takes salary; salaryman"
        ),
        "No script named … takes …; salaryman"
    );
    assert_eq!(cause("mcp_call_tool", json!({}), "private words"), "");
}

/// The cause is the result's error text; a result without one gives none, so its content can
/// never reach an entry's key. Serious kinds open an entry at the first hit.
#[test]
fn hits_carry_their_cause_priority_and_threshold() {
    let mut run = json!({});
    let mut hit = |result: Value| {
        run["pending"] = json!({"name":"file_edit","arguments":"{}","call_id":"c1"});
        let noted = events(&mut run, &result);
        hits(&noted, &Value::Null, &on()).remove(0)
    };
    let refused = hit(json!({"status":"rejected","error_kind":"stale","error":"File changed"}));
    assert_eq!(refused.cause, "File changed");
    assert_eq!(
        (refused.priority, refused.open),
        ("normal", Open::AcrossChats)
    );
    let opaque = hit(json!({"status":"error","output":{"text":"private words"}}));
    assert_eq!(opaque.cause, "");
    let printed = hit(json!({"status":"failed","output":"private words"}));
    assert_eq!(printed.cause, "");
    for (kind, priority) in [
        ("outcome_unknown", "high"),
        ("read_failed", "normal"),
        ("too_large", "normal"),
    ] {
        let serious = hit(json!({"status":"error","error_kind":kind}));
        assert_eq!((serious.priority, serious.open), (priority, Open::AtOnce));
    }
}

/// Token waste: a cut result paged back, a whole-file rewrite for a small change (not a
/// big one or a small file), and every result's size as a metric.
#[test]
fn token_waste_kinds_are_noted() {
    let mut run = json!({});
    // Paging back a cut result is the designed path: only the third recall of one call counts.
    let recall = |run: &mut Value, id: &str| {
        keys(
            run,
            "recall_compacted",
            json!({"tool_call_id":id}),
            json!({"status":"success"}),
        )
    };
    assert!(recall(&mut run, "c1").is_empty());
    assert!(recall(&mut run, "c9").is_empty());
    assert!(recall(&mut run, "c1").is_empty());
    assert_eq!(
        recall(&mut run, "c1"),
        ["recall_compacted: the same cut result paged back 3 times"]
    );
    assert!(recall(&mut run, "c1").is_empty(), "noted once per call");
    let write = |before: u64, added: u64| {
        json!({"status":"success","output":{"write_receipt":{
        "mode":"replace","lines_before":before,"diff_summary":{"added":added,"removed":added}}}})
    };
    assert_eq!(
        keys(&mut run, "file_write", json!({}), write(200, 3)),
        ["file_write: whole file rewritten for a small change"]
    );
    assert!(keys(&mut run, "file_write", json!({}), write(200, 60)).is_empty());
    assert!(keys(&mut run, "file_write", json!({}), write(20, 1)).is_empty());
    run["pending"] = json!({"name":"file_read","arguments":"{}","call_id":"c2"});
    let noted = events(&mut run, &json!({"output":{"full_output_bytes":9000}}));
    assert!(noted.contains(
        &json!({"metric":"bytes","tool":"file_read","n":9000,"call":"c2",
        "meta":{"tool":"file_read"}})
    ));
}

/// Empty-search streaks and slow calls are tracked on the run.
#[test]
fn streaks_are_counted_on_the_run() {
    let mut run = json!({});
    let none = json!({"status":"success","output":""});
    keys(&mut run, "file_search", json!({}), none.clone());
    keys(&mut run, "file_search", json!({}), none);
    assert_eq!(run["friction_empty"], 2);
    keys(
        &mut run,
        "file_search",
        json!({}),
        json!({"status":"success","output":"a.rs:1"}),
    );
    assert_eq!(run["friction_empty"], 0);
    run["pending"] = json!({"name":"build_work","arguments":"{}"});
    let noted = events(&mut run, &json!({"status":"success","elapsed_ms":90500}));
    assert!(noted
        .iter()
        .any(|event| event["metric"] == "wait" && event["n"] == 90));
}

/// Keys pass through with their evidence, pending builds come first, streaks count once at
/// their threshold, and slow calls and oversized results count each time at or over theirs.
#[test]
fn metrics_become_hits_at_their_thresholds() {
    let noted = [
        json!({"key":"file_edit: invalid_arguments","call":"c1","said":"bad path"}),
        json!({"metric":"empty","tool":"file_search","n":2}),
        json!({"metric":"empty","tool":"file_search","n":3}),
        json!({"metric":"empty","tool":"file_search","n":4}),
        json!({"metric":"wait","tool":"build_work","n":59}),
        json!({"metric":"wait","tool":"build_work","n":90}),
        json!({"metric":"bytes","tool":"file_read","n":32767}),
        json!({"metric":"bytes","tool":"file_read","n":50000}),
        json!({"metric":"unknown","tool":"x","n":99}),
    ];
    let builds = json!(["build_work: check failed"]);
    let found = hits(&noted, &builds, &on());
    let keys: Vec<&str> = found.iter().map(|hit| hit.key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "file_edit: invalid_arguments",
            "file_search: 3 empty searches in a row",
            "build_work: call over 60s",
            "file_read: result over 32768 bytes",
            "build_work: check failed",
        ]
    );
    assert_eq!(found[0].call.as_deref(), Some("c1"));
    assert_eq!(found[0].evidence, "bad path");
    let size = &found[3];
    assert_eq!((size.priority, size.open), ("low", Open::AtOnce));
    assert_eq!(found[4].open, Open::Friction);
}

/// Thresholds and the switch come from the agent's settings; the ability is off by default.
#[test]
fn settings_change_the_thresholds_and_default_off() {
    assert!(!Settings::from_value(&json!({})).enabled);
    let noted = [
        json!({"metric":"bytes","tool":"file_read","n":2000}),
        json!({"metric":"empty","tool":"file_search","n":2}),
    ];
    let settings = Settings::from_value(&json!({"result_bytes":1024,"empty_searches":"2"}));
    let keys: Vec<String> = hits(&noted, &json!(null), &settings)
        .into_iter()
        .map(|hit| hit.key)
        .collect();
    assert_eq!(
        keys,
        [
            "file_read: result over 1024 bytes",
            "file_search: 2 empty searches in a row"
        ]
    );
}

fn hit(key: &str, call: &str) -> Hit {
    Hit {
        key: key.into(),
        call: Some(call.into()),
        evidence: format!("said at {call}"),
        cause: String::new(),
        priority: "normal",
        open: Open::Friction,
        meta: Value::Null,
    }
}

/// A new kind opens an entry with a line for the agent, a repeat counts and keeps its
/// evidence and call, and the steps show the draft as overdue after the window.
#[test]
fn entries_open_count_and_go_overdue() {
    let settings = on();
    let mut reports = Reports::default();
    let opened = record(
        &mut reports,
        &[hit("file_search: invalid_arguments", "c1")],
        &settings,
        None,
    );
    assert_eq!(opened.len(), 1);
    assert!(opened[0].1.contains("report r1"), "{}", opened[0].1);
    assert!(record(
        &mut reports,
        &[hit("file_search: invalid_arguments", "c2")],
        &settings,
        None
    )
    .is_empty());
    let entry = &reports.entries[0];
    assert_eq!(entry.count, 2);
    assert_eq!(entry.calls, ["c1", "c2"]);
    assert_eq!(entry.evidence.len(), 2);
    assert_eq!(retained_calls(&reports), ["c1", "c2"]);
    let line = steps(&reports, &settings, false).unwrap();
    assert!(line.contains("needs a draft"), "{line}");
    for _ in 0..3 {
        count_call(&mut reports);
    }
    let line = steps(&reports, &settings, true).unwrap();
    assert!(line.contains("draft overdue"), "{line}");
    assert!(line.contains("compacted"), "{line}");
}

/// Drafts and settlements: proposed needs a spec path under docs/improvements, expected a
/// reason; a settled entry leaves the steps, the retained calls and the reminder.
#[test]
fn writes_draft_and_settle() {
    let settings = on();
    let mut reports = Reports::default();
    record(
        &mut reports,
        &[hit("file_read: same range reread", "c1")],
        &settings,
        None,
    );
    let draft =
        |report: &str, draft: Option<&str>, settle: Option<Outcome>, note: Option<&str>| Write {
            report: report.into(),
            draft: draft.map(Into::into),
            settle,
            note: note.map(Into::into),
        };
    assert!(write(
        &mut reports,
        draft("r9", Some("cache ranges per path"), None, None)
    )
    .is_err());
    assert!(write(&mut reports, draft("r1", None, None, None)).is_err());
    assert!(write(&mut reports, draft("r1", Some("short"), None, None)).is_err());
    let line = write(
        &mut reports,
        draft("r1", Some("Cache read ranges per path"), None, None),
    )
    .unwrap();
    assert_eq!(line, "r1 drafted: file_read: same range reread");
    assert_eq!(reports.entries[0].status, Status::Drafted);
    assert!(nudge(&reports, &settings, 1, &[]).is_some());
    for bad in [
        "notes.md",
        "docs/improvements/x.txt",
        "docs/improvements/../x.md",
    ] {
        assert!(
            write(
                &mut reports,
                draft("r1", None, Some(Outcome::Proposed), Some(bad))
            )
            .is_err(),
            "{bad}"
        );
    }
    assert!(write(
        &mut reports,
        draft("r1", None, Some(Outcome::Expected), Some("no"))
    )
    .is_err());
    write(
        &mut reports,
        draft(
            "r1",
            None,
            Some(Outcome::Proposed),
            Some("docs/improvements/file-read.md"),
        ),
    )
    .unwrap();
    assert_eq!(reports.entries[0].status, Status::Settled);
    assert!(steps(&reports, &settings, false).is_none());
    assert!(retained_calls(&reports).is_empty());
    assert!(nudge(&reports, &settings, 1, &[]).is_none());
    // A settled kind seen again counts but stays settled.
    record(
        &mut reports,
        &[hit("file_read: same range reread", "c3")],
        &settings,
        None,
    );
    assert_eq!(reports.entries[0].status, Status::Settled);
    assert_eq!(reports.entries[0].count, 2);
}

/// The reminder stops after the configured count.
#[test]
fn reminders_stop_at_the_setting() {
    let settings = Settings::from_value(&json!({"enabled":true,"turn_end_nudges":"1"}));
    let mut reports = Reports::default();
    record(&mut reports, &[hit("x: failed", "c1")], &settings, None);
    assert!(nudge(&reports, &settings, 1, &[])
        .unwrap()
        .contains("r1 x: failed (1x)"));
    assert!(nudge(&reports, &settings, 2, &[]).is_none());
}

/// The line a tool result carries names the id the next flush's record gives, and a
/// second result of the same kind before the flush opens no twin.
#[test]
fn preview_matches_record() {
    let settings = on();
    let mut reports = Reports::default();
    record(&mut reports, &[hit("a: failed", "c1")], &settings, None);
    let mut seen = known(&reports);
    let hits = [hit("b: failed", "c2"), hit("a: failed", "c3")];
    let lines = preview(&mut seen, &hits, &settings);
    assert_eq!(lines.len(), 1);
    assert!(
        lines[0].contains("b: failed; report r2 opened"),
        "{}",
        lines[0]
    );
    assert!(preview(&mut seen, &[hit("b: failed", "c4")], &settings).is_empty());
    let opened = record(&mut reports, &hits, &settings, None);
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0].1, lines[0]);
}

/// Entries link to the section open when seen: closing it is refused until they settle,
/// and the turn-end reminder waits while it is still at work.
#[test]
fn sections_hold_their_reports() {
    let settings = on();
    let list = json!({"sections":[
        {"id":"s1","status":"done","steps":[]},
        {"id":"s2","status":"open","steps":[
            {"id":"s2.1","status":"in_progress"},
            {"id":"s2.2","status":"open","closeout":true}]},
        {"id":"s3","status":"open","steps":[{"id":"s3.1","status":"open","closeout":true}]}]});
    let found = sections(&list);
    assert_eq!(found.current.as_deref(), Some("s2"));
    assert_eq!(found.busy, ["s2"]);
    let mut reports = Reports::default();
    record(
        &mut reports,
        &[hit("a: failed", "c1")],
        &settings,
        Some("s2"),
    );
    record(&mut reports, &[hit("b: failed", "c2")], &settings, None);
    let line = steps(&reports, &settings, false).unwrap();
    assert!(line.contains("before s2 closes"), "{line}");
    assert_eq!(due(&reports, &found.busy), ["r2 b: failed (1x)"]);
    let refusal = blocking(&reports, &["s2".into()]).unwrap();
    assert!(refusal.contains("r1 a: failed"), "{refusal}");
    assert!(refusal.contains(TOOL), "{refusal}");
    assert!(blocking(&reports, &["s3".into()]).is_none());
    assert_eq!(due(&reports, &[]).len(), 2);
}

/// The section close refusal is the reports' own gate: it opens no report.
#[test]
fn the_gate_refusal_is_not_friction() {
    let mut reports = Reports::default();
    record(&mut reports, &[hit("a: failed", "c1")], &on(), Some("s1"));
    let refusal = blocking(&reports, &["s1".into()]).unwrap();
    let mut run = json!({});
    let result = json!({"status":"error","error_kind":"task_list_rejected","output":refusal});
    assert!(keys(&mut run, "task_list_write", json!({}), result).is_empty());
}

/// The panel lists reports newest first with tool and kind split out; bad data shows none.
#[test]
fn panel_lists_reports_newest_first() {
    let stored = json!({"entries":[
        {"id":"r1","key":"file_read: not_found","count":2,"status":"settled","seen_at":1,
         "outcome":"expected","note":"missing on purpose","evidence":["a","b"]},
        {"id":"r2","key":"browser: invalid_request","count":1,"seen_at":4,"section":"s1"}
    ],"next":2,"calls":5});
    let view = panel(Some(stored));
    assert_eq!(view["total"], 2);
    assert_eq!(view["settled"], 1);
    assert_eq!(view["reports"][0]["id"], "r2");
    assert_eq!(view["reports"][0]["status"], "detected");
    assert_eq!(view["reports"][0]["section"], "s1");
    assert_eq!(view["reports"][1]["tool"], "file_read");
    assert_eq!(view["reports"][1]["kind"], "not_found");
    assert_eq!(view["reports"][1]["outcome"], "expected");
    assert_eq!(view["reports"][1]["evidence"], json!(["b", "a"]));
    assert_eq!(panel(Some(json!("bad")))["total"], 0);
    assert_eq!(panel(None)["reports"], json!([]));
}

/// A hit's facts keep ids and enum values and drop anything that could be free text.
#[test]
fn facts_keep_tokens_and_drop_free_text() {
    let meta = facts(
        "build_work",
        &json!({"action": "finish", "broker_id": "my task with spaces", "task_id": "fix-1"}),
        &json!({"status": "error", "error_kind": "outcome_unknown", "job_id": "a1b2-c3", "elapsed_ms": 1500, "error": "marker text"}),
    );
    assert_eq!(
        meta,
        json!({"tool": "build_work", "action": "finish", "status": "error",
               "error_kind": "outcome_unknown", "task_id": "fix-1", "job_id": "a1b2-c3",
               "elapsed_ms": 1500})
    );
}

/// #462 rule: no tool output text reaches an entry. A refusal's own text is kept with the
/// call's values masked; a result's output, a successful result and token waste keep none.
#[test]
fn no_tool_output_text_is_kept_as_evidence_or_cause() {
    let marker = "RESULT-TEXT-MARKER-7f3a";
    let all = |run: &mut Value, name: &str, args: Value, result: Value| {
        run["pending"] = json!({"name":name,"arguments":args.to_string(),"call_id":"c1"});
        events(run, &result)
    };
    let mut run = json!({});
    let mut seen = Vec::new();
    seen.extend(all(
        &mut run,
        "file_read",
        json!({"path":marker}),
        json!({"status":"rejected","error_kind":"invalid_arguments",
            "error":format!("file_read could not open {marker}"),"output":marker}),
    ));
    seen.extend(all(
        &mut run,
        "file_read",
        json!({}),
        json!({"status":"failed","error_kind":"read_failed","output":format!("{marker} body")}),
    ));
    for _ in 0..3 {
        seen.extend(all(
            &mut run,
            "recall_compacted",
            json!({"tool_call_id":"c7"}),
            json!({"status":"success","output":{"content":marker}}),
        ));
    }
    assert!(!seen.is_empty());
    for event in &seen {
        assert!(!event.to_string().contains(marker), "{event}");
    }
    assert!(seen
        .iter()
        .any(|event| event["said"] == "file_read could not open …"));
}
