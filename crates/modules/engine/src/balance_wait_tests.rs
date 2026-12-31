use super::*;
use webagent_models::catalog_switch::{CatalogReason, READER_TEXT};

async fn pool() -> SqlitePool {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    schema(&pool).await.unwrap();
    schema(&pool).await.unwrap();
    pool
}

fn blocked(payer: &str) -> CatalogBlocked {
    CatalogBlocked {
        owner: false,
        reason: CatalogReason::UsedUp,
        payer: payer.into(),
        above_free: false,
    }
}

/// A run of `payer`'s agent that began to wait at `since`.
fn waiting_run(id: &str, payer: &str, since: u64) -> Value {
    let mut run = json!({"id":id,"agent_id":"a","status":"paused","error":READER_TEXT});
    begin(&mut run, &blocked(payer), since);
    run
}

async fn listed(pool: &SqlitePool, id: &str, payer: &str, since: u64) -> Value {
    let run = waiting_run(id, payer, since);
    hold(pool, "chatter", &run, &blocked(payer)).await.unwrap();
    run
}

#[tokio::test]
async fn a_row_is_listed_until_24_hours_and_a_newer_wait_replaces_it() {
    let pool = pool().await;
    let mut run = listed(&pool, "r", "owner", 1_000).await;
    let end = 1_000 + EXPIRY;
    assert_eq!(payers(&pool, end - 1).await.unwrap(), ["owner"]);
    let payer = ["owner".to_owned()];
    let first = Retries::default()
        .next_rows(&pool, &payer, end - 1)
        .await
        .unwrap()
        .remove(0);
    assert_eq!((first.account.as_str(), first.wait), ("chatter", 1));
    // Waiting again: the row of the first wait can no longer remove the new one.
    begin(&mut run, &blocked("owner"), 2_000);
    hold(&pool, "chatter", &run, &blocked("owner"))
        .await
        .unwrap();
    remove(&pool, &first).await.unwrap();
    assert_eq!(payers(&pool, 2_000 + EXPIRY - 1).await.unwrap(), ["owner"]);
    assert!(payers(&pool, 2_000 + EXPIRY).await.unwrap().is_empty());
    // A run that does not wait is not listed.
    run["status"] = json!("stopped");
    hold(&pool, "chatter", &run, &blocked("owner"))
        .await
        .unwrap();
    assert!(payers(&pool, 0).await.unwrap().is_empty());
    listed(&pool, "s", "owner", 5).await;
    remove_account(&pool, "chatter").await.unwrap();
    assert!(payers(&pool, 5).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_pass_takes_at_most_its_number_and_serves_every_payer() {
    let pool = pool().await;
    for index in 0..150 {
        let payer = if index < 140 { "busy" } else { "small" };
        listed(&pool, &format!("r{index:03}"), payer, 1_000 + index).await;
    }
    let payers = payers(&pool, 2_000).await.unwrap();
    assert_eq!(payers, ["busy", "small"]);
    let mut retries = Retries::default();
    let rows = retries.next_rows(&pool, &payers, 2_000).await.unwrap();
    let of = |payer: &str| rows.iter().filter(|row| row.owner_id == payer).count();
    assert_eq!((rows.len(), of("busy"), of("small")), (PER_PASS, 90, 10));
    assert_eq!(rows[0].run_id, "r000", "the oldest first");
    // Runs waiting for their next try do not use up places.
    for row in &rows {
        retries.later(row, 2_000);
    }
    let next = retries.next_rows(&pool, &payers, 2_001).await.unwrap();
    assert_eq!(next.len(), 50);
    let again = retries
        .next_rows(&pool, &payers, 2_000 + RETRY)
        .await
        .unwrap();
    assert_eq!(again.len(), PER_PASS);
}

#[test]
fn a_row_is_matched_with_its_run_before_it_is_continued() {
    let row = Row {
        run_id: "r".into(),
        account: "chatter".into(),
        owner_id: "owner".into(),
        agent_id: "a".into(),
        wait: 2,
        since: 1_000,
    };
    let run = |status: &str, wait: Value| {
        json!({"status":status,"error":READER_TEXT,
            "balance_wait":{"wait":wait,"since":1_000}})
    };
    let at = |run: &Value, now| step(&row, Some(run), now);
    assert_eq!(at(&run("paused", json!(2)), 1_001), Step::Resume);
    assert_eq!(step(&row, None, 1_001), Step::Remove);
    for ended in ["cancelled", "completed", "failed"] {
        assert_eq!(at(&run(ended, json!(2)), 1_001), Step::Remove);
    }
    assert_eq!(at(&run("paused", json!(3)), 1_001), Step::Remove);
    // Not saved yet, or going on with its old mark.
    for early in [
        json!({"status":"running"}),
        run("paused", json!(1)),
        run("running", json!(2)),
    ] {
        assert_eq!(at(&early, 1_000 + UNMATCHED - 1), Step::Keep);
        assert_eq!(at(&early, 1_000 + UNMATCHED), Step::Remove);
    }
}

#[test]
fn only_a_run_paused_by_the_switch_waits() {
    let mut run = waiting_run("r", "owner", 1_000);
    let mark = waiting(&run).unwrap();
    assert_eq!(
        mark,
        Mark {
            wait: 1,
            since: 1_000
        }
    );
    assert_eq!(mark.stage(1_000 + EXPIRY - 1), Stage::Paused);
    assert_eq!(mark.stage(1_000 + EXPIRY), Stage::Expired);
    assert!(continues(&run, 1_000 + EXPIRY - 1) && !continues(&run, 1_000 + EXPIRY));
    // Going on, and then paused for another reason, with the old mark still there.
    resumed(&mut run);
    run["status"] = json!("queued");
    assert_eq!(waiting(&run), None);
    run["status"] = json!("paused");
    run["error"] = json!("Paused for app update");
    assert_eq!(waiting(&run), None);
    assert!(!continues(&run, 1_001));
    assert!(continues(&json!({"balance_since":1_000}), 1_001));
    assert_eq!(requested(&request_id(7)), Some(Some(7)));
    assert_eq!(requested("balance-resume-x"), Some(None));
    assert_eq!(requested("limit-resume-7"), None);
}

/// Waiting runs are looked at once for each change of what the catalog closes, in parts.
#[tokio::test]
async fn closed_models_are_looked_for_once_for_each_change() {
    let pool = pool().await;
    for run in 0..=PER_PASS {
        listed(&pool, &format!("r{run}"), "owner", 1_000).await;
    }
    listed(&pool, "other", "other", 1_000).await;
    let owner = ["owner".to_owned()];
    let mut retries = Retries::default();
    let mut counts = Vec::new();
    for seen in [(3, false), (3, false), (3, false), (4, false), (4, true)] {
        let rows = retries.closed_rows(&pool, &owner, seen).await.unwrap();
        assert!(rows.iter().all(|row| row.owner_id == "owner"));
        counts.push(rows.len());
    }
    assert_eq!(counts, [PER_PASS, 1, 0, PER_PASS, PER_PASS]);
    // One that could not be read comes once more without another change.
    let mut rows = retries.closed_rows(&pool, &owner, (4, true)).await.unwrap();
    let row = rows.pop().unwrap();
    let run = row.run_id.clone();
    retries.closed_later(row, 1_000 + EXPIRY - 1);
    let mut again = retries.closed_rows(&pool, &owner, (4, true)).await.unwrap();
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].run_id, run);
    // Its wait is over: it does not come back.
    retries.closed_later(again.remove(0), 1_000 + EXPIRY);
    let none = retries.closed_rows(&pool, &owner, (4, true)).await.unwrap();
    assert!(none.is_empty());
}
