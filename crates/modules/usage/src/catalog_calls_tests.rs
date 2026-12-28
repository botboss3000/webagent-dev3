use super::*;
use crate::reported;
use sqlx::sqlite::{SqliteJournalMode, SqlitePoolOptions};

fn seen(usage: Option<Value>, request_bytes: u64, received_bytes: u64) -> Seen {
    Seen {
        usage: usage.map(|usage| reported(&json!({ "usage": usage })).unwrap()),
        request_bytes,
        received_bytes,
    }
}

fn counts(input: u64, cached_input: u64, cache_write: u64, output: u64, estimated: bool) -> Counts {
    Counts {
        input,
        cached_input,
        cache_write,
        output,
        estimated,
        cost_micros: None,
    }
}

fn facts() -> Facts {
    serde_json::from_value(
        json!({"owner":"u_owner","agent":"agent-1","requester":"u_guest",
        "entry_id":"example_text","model":"example-text-1","kind":"reply","billable":true}),
    )
    .unwrap()
}

fn row(call: &str) -> Row {
    Row::new(
        &facts(),
        call.to_owned(),
        Outcome::Completed,
        counts(101_000, 0, 100_000, 500, false),
        1_798_275_580,
        1_798_275_595,
    )
}

/// A database file as the app opens it: write-ahead log, waiting at most `busy_ms` for a lock.
async fn database(busy_ms: u64) -> (tempfile::TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let pool = open(&dir, busy_ms).await;
    schema(&pool).await.unwrap();
    (dir, pool)
}

async fn open(dir: &tempfile::TempDir, busy_ms: u64) -> SqlitePool {
    let options = SqliteConnectOptions::new()
        .filename(dir.path().join("app.db"))
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(Duration::from_millis(busy_ms));
    SqlitePoolOptions::new()
        .max_connections(2)
        .connect_with(options)
        .await
        .unwrap()
}

async fn calls(pool: &SqlitePool) -> Vec<String> {
    sqlx::query_scalar("SELECT call_id FROM catalog_calls ORDER BY seq")
        .fetch_all(pool)
        .await
        .unwrap()
}

/// Insert one row at `seq`, finished `days` before `now`.
async fn aged(pool: &SqlitePool, seq: i64, now: i64, days: i64) {
    let mut db = pool.acquire().await.unwrap();
    let mut old = row(&format!("c_{seq}"));
    old.finished_at = now - days * DAY_SECONDS - 1;
    insert(&mut db, &[old]).await.unwrap();
    sqlx::query("UPDATE catalog_calls SET seq=? WHERE call_id=?")
        .bind(seq)
        .bind(format!("c_{seq}"))
        .execute(&mut *db)
        .await
        .unwrap();
}

#[test]
fn counts_follow_the_report_and_estimate_only_what_is_missing() {
    use Outcome::{Completed, Failed, Stopped};
    let report = json!({"input_tokens":900,"output_tokens":12,
        "input_tokens_details":{"cached_tokens":600,"cache_write_tokens":100}});
    // Completed and reported: exact, whatever was received.
    assert_eq!(
        count(Completed, &seen(Some(report.clone()), 4_000, 4_000)),
        counts(900, 600, 100, 12, false)
    );
    // Completed without a report.
    assert_eq!(
        count(Completed, &seen(None, 4_000, 400)),
        counts(1_000, 0, 0, 100, true)
    );
    // Stopped: the reported input, the larger output.
    assert_eq!(
        count(Stopped, &seen(Some(report.clone()), 4_000, 400)),
        counts(900, 600, 100, 100, true)
    );
    assert_eq!(
        count(Stopped, &seen(Some(report.clone()), 4_000, 40)),
        counts(900, 600, 100, 12, false)
    );
    assert_eq!(
        count(Stopped, &seen(None, 4_000, 400)),
        counts(1_000, 0, 0, 100, true)
    );
    assert_eq!(count(Stopped, &seen(None, 4_000, 0)), Counts::default());
    // Failed: the input is never estimated.
    assert_eq!(
        count(Failed, &seen(Some(report), 4_000, 400)),
        counts(900, 600, 100, 100, true)
    );
    assert_eq!(
        count(Failed, &seen(None, 4_000, 400)),
        counts(0, 0, 0, 100, true)
    );
    assert_eq!(count(Failed, &seen(None, 4_000, 0)), Counts::default());
}

/// 101,000 input tokens of which 100,000 were written to the cache cost $0.378 at $3 and $3.75.
#[test]
fn a_large_cache_write_stays_apart_from_new_input() {
    let usage = json!({"input_tokens":101_000,"output_tokens":0,
        "input_tokens_details":{"cached_tokens":0,"cache_write_tokens":100_000}});
    let found = count(Outcome::Completed, &seen(Some(usage), 0, 0));
    assert_eq!(found, counts(101_000, 0, 100_000, 0, false));
    let new = found.input - found.cached_input - found.cache_write;
    let micros = (new * 3_000_000 + found.cache_write * 3_750_000) / 1_000_000;
    assert_eq!(micros, 378_000);
}

#[test]
fn counts_stay_within_the_contract() {
    let count = |usage: Value| count(Outcome::Completed, &seen(Some(usage), 0, 0));
    let cut = count(json!({"input_tokens":100,"output_tokens":1,
        "input_tokens_details":{"cached_tokens":80,"cache_write_tokens":70}}));
    assert_eq!((cut.cached_input, cut.cache_write), (80, 20));
    let cost = |cost: f64| count(json!({"input_tokens":1,"output_tokens":1,"cost":cost}));
    assert_eq!(cost(0.00041).cost_micros, Some(410));
    assert_eq!(cost(0.000_410_2).cost_micros, Some(411));
    assert_eq!(cost(0.0).cost_micros, Some(0));
    let huge = super::count(Outcome::Completed, &seen(None, u64::MAX, u64::MAX));
    assert_eq!((huge.input, huge.output), (MAX_TOKENS, MAX_TOKENS));
}

#[test]
fn gemini_picture_reports_are_read() {
    let found = reported(&json!({"usageMetadata":{"promptTokenCount":12,
        "candidatesTokenCount":1_290,"thoughtsTokenCount":10,"totalTokenCount":1_312}}))
    .unwrap();
    assert_eq!(found["input_tokens"], 12);
    assert_eq!(found["output_tokens"], 1_300);
    assert!(reported(&json!({"usageMetadata":{}})).is_none());
}

#[test]
fn odd_values_are_brought_within_the_contract() {
    let odd = Facts {
        owner: "o".repeat(70),
        agent: "agent 1".into(),
        requester: "visitor\n1 \u{e9}".into(),
        entry_id: String::new(),
        model: format!("vendor/m\u{f6}del v1:{}", "x".repeat(200)),
        kind: "party".into(),
        billable: false,
    };
    let row = Row::new(&odd, "c_1".into(), Outcome::Failed, Counts::default(), 9, 5);
    assert_eq!(row.owner.len(), 64);
    assert_eq!(row.agent, "agent_1");
    assert_eq!(row.requester, "visitor_1 \u{e9}");
    assert_eq!(row.entry_id, "_");
    assert!(row.model.starts_with("vendor/m_del_v1:x") && row.model.len() == 128);
    assert_eq!(row.kind, "other");
    assert_eq!(row.finished_at, 9);
}

/// The contract's own examples (`read_usage` in protocol-examples.json, 12-26).
#[tokio::test]
async fn pages_match_the_contracts_examples() {
    let (_dir, pool) = database(1_000).await;
    let first = json!({"seq":12346,"call_id":"c_3dec843b02245b0c1005929a","owner":"u_owner_example",
        "agent":"agent-example","requester":"u_visitor_example","entry_id":"example_text",
        "model":"example-text-1","kind":"reply","input":101000,"cached_input":0,
        "cache_write":100000,"output":500,"outcome":"completed","estimated":false,
        "cost_micros":null,"billable":true,"started_at":1798275580,"finished_at":1798275595});
    let second = json!({"seq":12347,"call_id":"c_d5bd45688fd1df0e2a46804a","owner":"u_owner_example",
        "agent":"agent-example","requester":"u_visitor_example","entry_id":"example_text",
        "model":"example-text-1","kind":"safety_check","input":900,"cached_input":600,
        "cache_write":0,"output":12,"outcome":"stopped","estimated":true,"cost_micros":410,
        "billable":true,"started_at":1798275596,"finished_at":1798275598});
    let mut start = first.clone();
    start["seq"] = json!(1);
    start["call_id"] = json!("c_7d1d501157b858f7be4c765f");
    start["output"] = json!(0);
    start["outcome"] = json!("failed");
    start["billable"] = json!(false);
    let position = "c_b0a3581d58160531a44e1423";
    let mut db = pool.acquire().await.unwrap();
    let mut read = row(position);
    read.owner = "u_owner_example".into();
    for (seq, value) in [
        (1, Some(&start)),
        (12345, None),
        (12346, Some(&first)),
        (12347, Some(&second)),
    ] {
        let row = value.map_or_else(|| read.clone(), written);
        insert(&mut db, std::slice::from_ref(&row)).await.unwrap();
        sqlx::query("UPDATE catalog_calls SET seq=? WHERE call_id=?")
            .bind(seq)
            .bind(&row.call_id)
            .execute(&mut *db)
            .await
            .unwrap();
    }
    drop(db);
    let rows = |rows: Vec<Value>| Page::Rows {
        rows,
        more: false,
        newest_seq: 12347,
    };
    let found = page(&pool, 12345, Some(position)).await.unwrap();
    assert_eq!(found, rows(vec![first, second]));
    let found = page(&pool, 12347, Some("c_d5bd45688fd1df0e2a46804a"));
    assert_eq!(found.await.unwrap(), rows(vec![]));
    let Page::Rows { rows, .. } = page(&pool, 0, None).await.unwrap() else {
        panic!("rows expected");
    };
    assert_eq!(rows[0], start);
    for (after, call) in [
        (12345, None),
        (12345, Some("c_other")),
        (12344, Some(position)),
        (99999, Some(position)),
    ] {
        assert_eq!(
            page(&pool, after, call).await.unwrap(),
            Page::PositionLost,
            "{after} {call:?}"
        );
    }
}

/// The row the contract's `value` describes.
fn written(value: &Value) -> Row {
    let text = |name: &str| value[name].as_str().unwrap().to_owned();
    let number = |name: &str| value[name].as_u64().unwrap();
    let facts = Facts {
        owner: text("owner"),
        agent: text("agent"),
        requester: text("requester"),
        entry_id: text("entry_id"),
        model: text("model"),
        kind: text("kind"),
        billable: value["billable"] == true,
    };
    let counts = Counts {
        input: number("input"),
        cached_input: number("cached_input"),
        cache_write: number("cache_write"),
        output: number("output"),
        estimated: value["estimated"] == true,
        cost_micros: value["cost_micros"].as_u64(),
    };
    let outcome = match text("outcome").as_str() {
        "completed" => Outcome::Completed,
        "stopped" => Outcome::Stopped,
        _ => Outcome::Failed,
    };
    Row::new(
        &facts,
        text("call_id"),
        outcome,
        counts,
        value["started_at"].as_i64().unwrap(),
        value["finished_at"].as_i64().unwrap(),
    )
}

/// Following `more` page by page reads every call once, within both limits.
#[tokio::test]
async fn pages_end_at_their_limits() {
    let (_dir, pool) = database(1_000).await;
    let mut db = pool.acquire().await.unwrap();
    // As large as a row gets.
    let large: Vec<Row> = (0..200)
        .map(|n| {
            let mut row = row(&format!("c_{n:0>62}"));
            row.requester = "r".repeat(128);
            row.model = "m".repeat(128);
            row.owner = "o".repeat(64);
            row
        })
        .collect();
    insert(&mut db, &large).await.unwrap();
    let small: Vec<Row> = (0..700).map(|n| row(&format!("c_small{n}"))).collect();
    insert(&mut db, &small).await.unwrap();
    drop(db);
    let (mut after, mut call, mut read, mut pages) = (0, None::<String>, Vec::new(), 0);
    loop {
        let Page::Rows {
            rows,
            more,
            newest_seq,
        } = page(&pool, after, call.as_deref()).await.unwrap()
        else {
            panic!("position lost");
        };
        assert_eq!(newest_seq, 900);
        assert!(!rows.is_empty() && rows.len() <= 500);
        assert!(json!(rows).to_string().len() <= 48_000);
        pages += 1;
        let last = rows.last().unwrap();
        after = last["seq"].as_i64().unwrap();
        call = last["call_id"].as_str().map(str::to_owned);
        read.extend(rows.iter().map(|row| row["seq"].as_i64().unwrap()));
        if !more {
            break;
        }
    }
    assert_eq!(read, (1..=900).collect::<Vec<i64>>());
    assert!(pages > 3, "{pages}");
}

#[tokio::test]
async fn the_feed_keeps_its_random_name() {
    let (dir, pool) = database(1_000).await;
    let name = |pool: SqlitePool| async move {
        sqlx::query_scalar::<_, String>("SELECT feed_id FROM catalog_feed")
            .fetch_all(&pool)
            .await
            .unwrap()
    };
    let first = name(pool.clone()).await;
    assert_eq!((first.len(), first[0].len()), (1, 32));
    schema(&pool).await.unwrap();
    assert_eq!(name(open(&dir, 1_000).await).await, first);
    let (_other, other) = database(1_000).await;
    assert_ne!(name(other).await, first);
}

#[tokio::test]
async fn queued_calls_are_written_and_drained_once() {
    let (_dir, pool) = database(1_000).await;
    let recorder = Recorder::start(&pool, unread());
    recorder.submit(row("c_1"));
    recorder.submit(row("c_2"));
    tokio::time::timeout(Duration::from_secs(5), async {
        while calls(&pool).await.len() < 2 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    // The same call again, as after a commit whose answer was lost, and more than one batch.
    recorder.submit(row("c_1"));
    for n in 3..2_503 {
        recorder.submit(row(&format!("c_{n}")));
    }
    assert_eq!(recorder.drain(DRAIN_LIMIT).await, 0);
    let written = calls(&pool).await;
    assert_eq!(written.len(), 2_502);
    assert_eq!(written[2_501], "c_2502");
    assert_eq!(recorder.lost(), 0);
    // Too late: counted, not written.
    recorder.submit(row("c_late"));
    assert_eq!(recorder.lost(), 1);
    assert_eq!(recorder.drain(DRAIN_LIMIT).await, 0);
}

#[tokio::test]
async fn a_locked_database_is_tried_again_without_duplicates() {
    let (_dir, pool) = database(20).await;
    let lock = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let recorder = Recorder::start(&pool, unread());
    recorder.submit(row("c_1"));
    tokio::time::sleep(Duration::from_millis(700)).await;
    recorder.submit(row("c_2"));
    assert_eq!(recorder.rows().len(), 2);
    lock.rollback().await.unwrap();
    assert_eq!(recorder.drain(DRAIN_LIMIT).await, 0);
    assert_eq!(calls(&pool).await, ["c_1", "c_2"]);
}

/// A batch comes again when nobody knows whether it was committed.
#[tokio::test]
async fn a_repeated_batch_leaves_no_gap_in_the_numbers() {
    let (_dir, pool) = database(20).await;
    let mut db = pool.acquire().await.unwrap();
    insert(&mut db, &[row("c_a")]).await.unwrap();
    insert(&mut db, &[row("c_a"), row("c_b")]).await.unwrap();
    insert(&mut db, &[row("c_a"), row("c_b"), row("c_c")])
        .await
        .unwrap();
    let numbers: Vec<(i64, String)> =
        sqlx::query_as("SELECT seq,call_id FROM catalog_calls ORDER BY seq")
            .fetch_all(&mut *db)
            .await
            .unwrap();
    let wanted = [(1, "c_a"), (2, "c_b"), (3, "c_c")].map(|(seq, id)| (seq, id.to_owned()));
    assert_eq!(numbers, wanted);
}

#[tokio::test]
async fn rows_left_at_the_limit_and_past_a_full_queue_are_counted() {
    let (_dir, pool) = database(20).await;
    let _lock = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let recorder = Recorder::holding(2).writing(&pool, unread());
    for n in 0..3 {
        recorder.submit(row(&format!("c_{n}")));
    }
    assert_eq!(recorder.lost(), 1);
    assert_eq!(recorder.drain(Duration::from_millis(300)).await, 2);
    assert_eq!(recorder.lost(), 3);
}

/// A row the table refuses is dropped and counted; its neighbours are written.
#[tokio::test]
async fn a_refused_row_does_not_hold_up_the_others() {
    let (_dir, pool) = database(1_000).await;
    let recorder = Recorder::start(&pool, unread());
    recorder.submit(row("c_1"));
    recorder.submit(row("not allowed"));
    recorder.submit(row("c_2"));
    assert_eq!(recorder.drain(DRAIN_LIMIT).await, 0);
    assert_eq!(calls(&pool).await, ["c_1", "c_2"]);
    assert_eq!(recorder.lost(), 1);
}

/// Two processes write one file while a reader follows `seq`: it misses no call.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reader_misses_nothing_from_two_writers() {
    let (dir, pool) = database(5_000).await;
    let other = open(&dir, 5_000).await;
    let writers = [
        Recorder::start(&pool, unread()),
        Recorder::start(&other, unread()),
    ];
    let sending = async {
        for n in 0..300 {
            for (index, writer) in writers.iter().enumerate() {
                writer.submit(row(&format!("c_{index}_{n}")));
            }
            tokio::time::sleep(Duration::from_millis(3)).await;
        }
        for writer in &writers {
            assert_eq!(writer.drain(DRAIN_LIMIT).await, 0);
        }
    };
    let reading = async {
        let (mut after, mut call, mut seen) = (0, None::<String>, Vec::new());
        while seen.len() < 600 {
            let found = page(&pool, after, call.as_deref()).await.unwrap();
            let Page::Rows { rows, .. } = found else {
                panic!("position lost");
            };
            for row in rows {
                after = row["seq"].as_i64().unwrap();
                call = row["call_id"].as_str().map(str::to_owned);
                seen.extend(call.clone());
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        seen
    };
    let both = async { tokio::join!(sending, reading).1 };
    let mut seen = tokio::time::timeout(Duration::from_secs(30), both)
        .await
        .unwrap();
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 600);
}

#[tokio::test]
async fn old_calls_are_deleted_but_unread_and_newest_ones_stay() {
    let now = 1_800_000_000;
    let (_dir, pool) = database(1_000).await;
    for (seq, days) in [(1, 8), (2, 6), (3, 8), (4, 8), (5, 40), (6, 40)] {
        aged(&pool, seq, now, days).await;
    }
    let mut db = pool.acquire().await.unwrap();
    // Read up to 3: 1 is old and read, 2 is young, 3 is the position, the rest is unread.
    assert_eq!(prune(&mut db, now, Some(3)).await.unwrap(), 1);
    assert_eq!(calls(&pool).await, ["c_2", "c_3", "c_4", "c_5", "c_6"]);
    // Nobody reads: 35 days, but never the newest.
    assert_eq!(prune(&mut db, now, None).await.unwrap(), 1);
    assert_eq!(calls(&pool).await, ["c_2", "c_3", "c_4", "c_6"]);
    // Read further than what is left: the newest still stays.
    assert_eq!(prune(&mut db, now, Some(100)).await.unwrap(), 2);
    assert_eq!(calls(&pool).await, ["c_2", "c_6"]);
}

/// The writer cleans at its start, in steps; an unknown position deletes nothing.
#[tokio::test]
async fn the_writer_cleans_at_its_start() {
    let (_dir, pool) = database(1_000).await;
    let old: Vec<Row> = (0..2_500)
        .map(|n| {
            let mut row = row(&format!("c_{n}"));
            row.finished_at = now() - 60 * DAY_SECONDS;
            row
        })
        .collect();
    let mut db = pool.acquire().await.unwrap();
    insert(&mut db, &old).await.unwrap();
    drop(db);
    let asked = Arc::new(Notify::new());
    let unknown: Confirmed = Arc::new({
        let asked = asked.clone();
        move || {
            asked.notify_one();
            Box::pin(async { anyhow::bail!("unreadable") })
        }
    });
    let recorder = Recorder::start(&pool, unknown);
    asked.notified().await;
    recorder.drain(DRAIN_LIMIT).await;
    assert_eq!(calls(&pool).await.len(), 2_500);
    let _writer = Recorder::start(&pool, unread());
    tokio::time::timeout(Duration::from_secs(10), async {
        while calls(&pool).await.len() > 1 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(calls(&pool).await, ["c_2499"]);
}

/// What the billing connection asks besides pages: the list's name, one position, and since when
/// calls wait.
#[tokio::test]
async fn positions_and_waiting_calls_are_found() {
    let (_dir, pool) = database(1_000).await;
    let (name, newest) = feed(&pool).await.unwrap();
    assert_eq!((name.len(), newest), (32, 0));
    assert_eq!(first_unread(&pool, 0).await.unwrap(), None);
    let mut free = row("c_1");
    free.billable = false;
    free.finished_at = 100;
    let mut charged = row("c_2");
    charged.finished_at = 200;
    let mut db = pool.acquire().await.unwrap();
    insert(&mut db, &[free, charged]).await.unwrap();
    drop(db);
    assert_eq!(feed(&pool).await.unwrap(), (name, 2));
    assert!(is_at(&pool, 1, "c_1").await.unwrap());
    assert!(!is_at(&pool, 1, "c_2").await.unwrap());
    assert!(!is_at(&pool, 3, "c_3").await.unwrap());
    assert_eq!(first_unread(&pool, 0).await.unwrap(), Some(100));
    assert_eq!(first_unconfirmed(&pool, 0).await.unwrap(), Some(200));
    assert_eq!(first_unconfirmed(&pool, 2).await.unwrap(), None);
}
