use super::*;

fn vector() -> RevisionVector {
    RevisionVector {
        principals: Some(Principals {
            owner_id: "owner".into(),
            caller_epoch: 1,
            owner_epoch: 2,
            caller_instance: 11,
            owner_instance: 12,
        }),
        agent: Some(agent(3)),
        session: Some(SessionRevisions {
            record: 4,
            mode: 5,
            abilities: 6,
        }),
        header: Some(SessionHeader {
            status: Some("active".into()),
            agent_id: Some("agent".into()),
            participation: "{}".into(),
        }),
        participant: Some(false),
        model_catalog: Some(7),
        platform: Some(8),
        policy: Some("digest".into()),
    }
}

fn agent(epoch: i64) -> AgentRevision {
    AgentRevision {
        instance: "instance".into(),
        epoch,
    }
}

fn baseline() -> Baseline {
    Baseline {
        vector: vector(),
        access: "access".into(),
        mode_revision: 9,
        run_id: "run".into(),
        generation: "generation".into(),
        session_id: "session".into(),
        agent_id: "agent".into(),
        requester: "user".into(),
        caller: "member",
        candidate: Some(0),
    }
}

fn agreeing() -> Observed {
    Observed {
        model_authorized: Some(true),
        mode_revision: Some(9),
        access: Some("access".into()),
    }
}

#[test]
fn an_unchanged_vector_with_equal_inputs_stands() {
    assert_eq!(
        compare(&baseline(), &vector(), &agreeing()),
        Outcome::Unchanged
    );
    // Parts the check did not reach are not compared.
    assert_eq!(
        compare(&baseline(), &vector(), &Observed::default()),
        Outcome::Unchanged
    );
}

#[test]
fn each_moved_part_is_named_and_a_missing_value_counts_as_moved() {
    // The session record counter alone moves nothing: the header stands for the record.
    let mut now = vector();
    now.session.as_mut().unwrap().record += 5;
    assert_eq!(compare(&baseline(), &now, &agreeing()), Outcome::Unchanged);
    let cases: [(&str, fn(&mut RevisionVector)); 15] = [
        ("header", |v| {
            v.header.as_mut().unwrap().status = Some("archived".into())
        }),
        ("participant", |v| v.participant = Some(true)),
        ("header", |v| v.header = None),
        ("accounts", |v| {
            v.principals.as_mut().unwrap().caller_epoch += 1
        }),
        // A re-created account or agent: same counter, new instance.
        ("accounts", |v| {
            v.principals.as_mut().unwrap().caller_instance += 1
        }),
        ("accounts", |v| {
            v.principals.as_mut().unwrap().owner_instance += 1
        }),
        ("agent", |v| v.agent = Some(agent(4))),
        ("agent", |v| {
            v.agent.as_mut().unwrap().instance = "other".into()
        }),
        ("session_mode", |v| v.session.as_mut().unwrap().mode += 1),
        ("session_abilities", |v| {
            v.session.as_mut().unwrap().abilities += 1
        }),
        ("model_catalog", |v| v.model_catalog = None),
        ("platform", |v| v.platform = Some(9)),
        ("platform", |v| v.platform = None),
        ("policy", |v| v.policy = Some("other".into())),
        ("accounts", |v| v.principals = None),
    ];
    for (part, change) in cases {
        let mut now = vector();
        change(&mut now);
        assert_eq!(
            compare(&baseline(), &now, &agreeing()),
            Outcome::Changed {
                moved: vec![part],
                effect: false
            }
        );
    }
    // Missing on both sides is still moved: nothing unreadable ever stands.
    let mut before = baseline();
    before.vector.agent = None;
    let mut now = vector();
    now.agent = None;
    assert!(matches!(
        compare(&before, &now, &agreeing()),
        Outcome::Changed { .. }
    ));
}

#[test]
fn a_changed_input_under_an_unchanged_vector_is_a_disagreement() {
    let observed = Observed {
        model_authorized: Some(false),
        mode_revision: Some(10),
        access: Some("other".into()),
    };
    assert_eq!(
        compare(&baseline(), &vector(), &observed),
        Outcome::Disagreement {
            parts: vec!["model", "mode", "access"]
        }
    );
    let mut now = vector();
    now.agent = Some(agent(99));
    assert_eq!(
        compare(&baseline(), &now, &observed),
        Outcome::Changed {
            moved: vec!["agent"],
            effect: true
        }
    );
}

#[test]
fn record_counts_each_outcome_and_keeps_a_content_free_example() {
    // Its own counts (#423): nothing else in the process adds to or takes from them.
    let shadow = Shadow::new();
    shadow.record_at(Kind::ToolCheck, &baseline(), &vector(), &agreeing(), None);
    let mut moved = vector();
    moved.agent = Some(agent(4));
    shadow.record_at(Kind::ToolCheck, &baseline(), &moved, &agreeing(), None);
    let wrong = Observed {
        access: Some("other".into()),
        ..agreeing()
    };
    shadow.record_at(Kind::ToolCheck, &baseline(), &vector(), &wrong, None);
    let after = shadow.counts[Kind::ToolCheck.index()].values();
    // Checks, unchanged, changed, changed without effect, disagreements.
    assert_eq!(after, [3, 1, 1, 1, 1]);
    let example = shadow.pending_example.lock().unwrap()[Kind::ToolCheck.index()]
        .clone()
        .unwrap();
    assert_eq!(example["parts"], json!(["access"]));
    assert_eq!(example["run_id"], "run");
    let text = example.to_string();
    assert!(
        !text.contains("\"access\":\"access\""),
        "no access digest copied: {text}"
    );
}

#[tokio::test]
async fn flush_adds_only_new_counts_and_reports_both_kinds() {
    // Its own counts (#423): nothing else in the process adds to or takes from them.
    let shadow = Shadow::new();
    let root = tempfile::tempdir().unwrap();
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(root.path().join("app.db"))
                .create_if_missing(true),
        )
        .await
        .unwrap();
    let empty = report(&pool).await;
    assert_eq!(empty["kinds"]["fence"]["checks"], 0);
    assert_eq!(empty["kinds"]["tool_check"]["disagreements"], 0);
    shadow.record_at(Kind::Fence, &baseline(), &vector(), &agreeing(), None);
    shadow.write(&pool).await.unwrap();
    let first = report(&pool).await["kinds"]["fence"]["checks"]
        .as_i64()
        .unwrap();
    assert_eq!(first, 1);
    // A second write without new checks adds nothing.
    shadow.write(&pool).await.unwrap();
    assert_eq!(report(&pool).await["kinds"]["fence"]["checks"], 1);
    assert_eq!(report(&pool).await["decides"], "full recomputation");
    // Per-part and per-caller counts.
    let mut moved = vector();
    moved.platform = Some(9);
    let refused = Observed {
        model_authorized: Some(false),
        ..Observed::default()
    };
    shadow.record_at(Kind::ModelReturn, &baseline(), &moved, &refused, None);
    shadow.record_at(Kind::ModelReturn, &baseline(), &vector(), &agreeing(), None);
    shadow.write(&pool).await.unwrap();
    let report = report(&pool).await;
    let kind = &report["kinds"]["model_return"];
    assert_eq!(kind["checks"], 2);
    assert_eq!(kind["parts"]["platform"]["changed"], 1);
    assert_eq!(kind["parts"]["platform"]["changed_with_effect"], 1);
    assert_eq!(kind["parts"]["agent"]["changed"], 0);
    assert_eq!(kind["callers"]["member"]["checks"], 2);
    assert_eq!(kind["callers"]["member"]["changed_with_effect"], 1);
    assert_eq!(kind["callers"]["guest"]["checks"], 0);
    for kind in KINDS {
        assert!(report["kinds"][kind.name()]["parts"]["candidate"].is_object());
    }
}

#[test]
fn a_moved_candidate_is_a_changed_subject_not_a_disagreement() {
    let refused = Observed {
        model_authorized: Some(false),
        ..Observed::default()
    };
    // Failover moved the run to another candidate after the step top.
    assert_eq!(
        compare_at(&baseline(), &vector(), &refused, Some(1)),
        Outcome::Changed {
            moved: vec!["candidate"],
            effect: true
        }
    );
    // The same candidate, or none known, is compared as before.
    assert_eq!(
        compare_at(&baseline(), &vector(), &agreeing(), Some(0)),
        Outcome::Unchanged
    );
    assert_eq!(
        compare_at(&baseline(), &vector(), &refused, None),
        Outcome::Disagreement {
            parts: vec!["model"]
        }
    );
}

#[test]
fn detail_counts_each_moved_part_and_the_caller_class() {
    let mut detail = Detail::new();
    let mut now = vector();
    now.platform = Some(9);
    now.session.as_mut().unwrap().mode += 1;
    add_detail(
        &mut detail,
        Kind::Fence,
        "owner",
        &compare(&baseline(), &now, &agreeing()),
    );
    add_detail(
        &mut detail,
        Kind::Fence,
        "owner",
        &Outcome::Disagreement {
            parts: vec!["access"],
        },
    );
    add_detail(&mut detail, Kind::Fence, "owner", &Outcome::Unchanged);
    assert_eq!(detail[&(0, "caller", "owner")], [3, 1, 0, 1]);
    assert_eq!(detail[&(0, "part", "platform")], [0, 1, 0, 0]);
    assert_eq!(detail[&(0, "part", "session_mode")], [0, 1, 0, 0]);
    assert!(!detail.contains_key(&(0, "part", "agent")));
}

#[test]
fn baselines_answer_only_their_own_generation() {
    remember(baseline());
    assert!(super::baseline("run", "generation").is_some());
    assert!(super::baseline("run", "older").is_none());
    assert!(super::baseline("other-run", "generation").is_none());
}

#[test]
fn a_step_without_a_starting_point_drops_the_runs_older_baseline() {
    // A step whose starting point was skipped by sampling, or whose `CallContext` failed,
    // builds none: the older step's baseline must not stay to be compared.
    let older = Baseline {
        run_id: "forget-run".into(),
        ..baseline()
    };
    remember(older.clone());
    assert!(super::baseline("forget-run", "generation").is_some());
    assert!(step_baseline("forget-run", None).is_none());
    assert!(super::baseline("forget-run", "generation").is_none());
    // A step that built one gets it back (`shadow_baseline` already remembered it).
    assert!(step_baseline("forget-run", Some(older)).is_some());
}

#[tokio::test]
async fn the_report_shows_skipped_checks_step_tops_and_each_loops_sampling_state() {
    let root = tempfile::tempdir().unwrap();
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(root.path().join("app.db"))
                .create_if_missing(true),
        )
        .await
        .unwrap();
    // The rows a loop writes (`note_skipped`, `note_step_top`, `write_loop`), on a local pool.
    sqlx::query(
        "CREATE TABLE revision_shadow_detail(kind TEXT NOT NULL, dimension TEXT NOT NULL,
        name TEXT NOT NULL, checks INTEGER NOT NULL, changed INTEGER NOT NULL,
        changed_with_effect INTEGER NOT NULL, disagreements INTEGER NOT NULL,
        PRIMARY KEY(kind,dimension,name))",
    )
    .execute(&pool)
    .await
    .unwrap();
    for (kind, dimension, name, values) in [
        ("tool_check", "load", "skipped", [7, 0, 0, 0]),
        ("step_top", "load", "read", [5, 0, 0, 0]),
        ("step_top", "load", "skipped", [4, 0, 0, 0]),
        ("sampling", "loop", "1", [1, 1700, 9, 10]),
        ("sampling", "loop_updated", "1", [1800, 2, 0, 0]),
    ] {
        sqlx::query("INSERT INTO revision_shadow_detail VALUES(?,?,?,?,?,?,?)")
            .bind(kind)
            .bind(dimension)
            .bind(name)
            .bind(values[0])
            .bind(values[1])
            .bind(values[2])
            .bind(values[3])
            .execute(&pool)
            .await
            .unwrap();
    }
    let report = report(&pool).await;
    assert_eq!(report["kinds"]["tool_check"]["skipped_by_load"], 7);
    assert_eq!(report["kinds"]["fence"]["skipped_by_load"], 0);
    assert_eq!(
        report["sampling"]["step_top"],
        json!({"read": 5, "skipped": 4})
    );
    assert_eq!(
        report["sampling"]["loops"],
        json!([{"loop": 1, "on_now": true, "since": 1700, "in_flight": 9, "ceiling": 10,
            "updated_at": 1800, "mode": "always"}])
    );
    // The load rows are not read as parts or callers.
    assert!(report["kinds"]["tool_check"]["callers"]["skipped"].is_null());
}

#[tokio::test]
async fn a_flip_in_a_process_without_a_loop_place_clears_its_flag_and_writes_nothing() {
    use super::super::config::{RevisionShadow, Sampling};
    use super::super::shadow_sampling::Sampler;
    let root = tempfile::tempdir().unwrap();
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(root.path().join("app.db"))
                .create_if_missing(true),
        )
        .await
        .unwrap();
    let sampler = Sampler::new();
    sampler.configure(
        &RevisionShadow {
            sampling: Sampling::Always,
            ..RevisionShadow::default()
        },
        10,
        1,
    );
    assert!(sampler.refresh(1_000));
    assert!(sampler.flipped());
    // No partition member (the API process, or a process that never joined a loop): the
    // flag is cleared and no statement runs (the table does not even exist here).
    write_loop(&pool, sampler.take_row(), None).await.unwrap();
    assert!(!sampler.flipped());
    assert!(sampler.take_row().is_none());
    // A loop member writes its row once per change.
    sampler.note_in_flight(3);
    sqlx::query(
        "CREATE TABLE revision_shadow_detail(kind TEXT NOT NULL, dimension TEXT NOT NULL,
        name TEXT NOT NULL, checks INTEGER NOT NULL, changed INTEGER NOT NULL,
        changed_with_effect INTEGER NOT NULL, disagreements INTEGER NOT NULL,
        PRIMARY KEY(kind,dimension,name))",
    )
    .execute(&pool)
    .await
    .unwrap();
    let member = crate::partition::Member::new(1, 2);
    write_loop(&pool, sampler.take_row(), member).await.unwrap();
    let loops = &report(&pool).await["sampling"]["loops"];
    assert_eq!(loops[0]["loop"], 1);
    assert_eq!(loops[0]["on_now"], true);
    assert_eq!(loops[0]["in_flight"], 3);
    assert_eq!(loops[0]["mode"], "always");
}

/// Two flushes at once in one process add the counts once: the second waits for the first's
/// write and finds nothing left to add. Without `writing` both computed the same delta (the
/// pending example lets both past `last_flush`) and the table got it twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_flushes_at_once_add_the_counts_once() {
    // Its own counts (#423): nothing else in the process adds to or takes from them.
    let shadow = Shadow::new();
    let app = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    // A count large enough that a double write would show at once.
    let index = Kind::ApprovedDispatch.index();
    shadow.counts[index]
        .checks
        .fetch_add(1_000_000, Ordering::Relaxed);
    shadow.pending_example.lock().unwrap()[index] =
        Some(json!({"kind": "approved_dispatch", "test": true}));
    tokio::join!(shadow.flush(&app), shadow.flush(&app));
    let written: i64 = sqlx::query_scalar("SELECT checks FROM revision_shadow WHERE kind=?")
        .bind(Kind::ApprovedDispatch.name())
        .fetch_one(&app)
        .await
        .unwrap();
    let counted = shadow.counts[index].checks.load(Ordering::Relaxed);
    assert_eq!(counted, 1_000_000);
    assert_eq!(
        written, 1_000_000,
        "written once, not twice: the same counts must not be added twice"
    );
}

async fn file_pool(root: &tempfile::TempDir, name: &str) -> sqlx::SqlitePool {
    sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(root.path().join(name))
                .create_if_missing(true),
        )
        .await
        .unwrap()
}

async fn tables(pool: &sqlx::SqlitePool) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type='table' AND name LIKE 'revision_shadow%' ORDER BY name",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn an_idle_write_runs_no_statement() {
    // #423 audit: with nothing recorded a write creates no table (an idle flush touches nothing).
    let shadow = Shadow::new();
    let root = tempfile::tempdir().unwrap();
    let pool = file_pool(&root, "app.db").await;
    shadow.write(&pool).await.unwrap();
    assert!(tables(&pool).await.is_empty(), "{:?}", tables(&pool).await);
}

#[tokio::test]
async fn one_shadow_writes_to_a_second_database_too() {
    // #423: a remembered "tables exist" flag broke the write to a second database.
    let shadow = Shadow::new();
    let root = tempfile::tempdir().unwrap();
    let first = file_pool(&root, "a.db").await;
    let second = file_pool(&root, "b.db").await;
    shadow.record_at(Kind::Fence, &baseline(), &vector(), &agreeing(), None);
    shadow.write(&first).await.unwrap();
    shadow.record_at(Kind::Fence, &baseline(), &vector(), &agreeing(), None);
    shadow.write(&second).await.unwrap();
    assert_eq!(report(&first).await["kinds"]["fence"]["checks"], 1);
    assert_eq!(report(&second).await["kinds"]["fence"]["checks"], 1);
}
