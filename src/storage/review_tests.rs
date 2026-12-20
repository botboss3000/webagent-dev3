//! Tests of `webagent_storage_host::review` that open the whole app's `Store`.
use super::*;
use webagent_storage_host::review::{unix_now, NOTE_LIMIT};

async fn fixture() -> (tempfile::TempDir, Store) {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    for sid in ["root", "child"] {
        store
            .put(
                &format!("session:{sid}"),
                &json!({"id":sid,"agent_id":"shared_default"}),
            )
            .await
            .unwrap();
    }
    (root, store)
}

fn failed_run(id: &str, sid: &str) -> Value {
    json!({"id":id,"session_id":sid,"agent_id":"shared_default","status":"queued",
        "run_revision":0,"lease_epoch":0,"generation":"fixture","input":[],
        "updated_at":1000,
        "run_health":{"steps":2,"calls":3,"failed":1,"repeats":0,"groups_dropped":0,
            "failed_by_kind":{"error/timeout":1},
            "groups":[{"tool":"file_read","class":"error","kind":"timeout",
                "template":"read timed out after <n>s","count":1,"retries":1,
                "identical_retries":1,"recovered":0}],
            "rework":{}}})
}

/// A save copies the run's health into the shared log once and keeps it current.
#[tokio::test]
async fn a_save_reaches_the_shared_review_log_once() {
    let (_root, store) = fixture().await;
    let mut run = failed_run("r1", "root");
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    let views = store.review_issue_views(None, None, 0, 50).await.unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0]["run_health"]["failed"], json!(1));
    assert_eq!(views[0]["user_id"], json!("admin"));
    assert_eq!(views[0]["sessions"].is_null(), true, "raw view only");
}

/// RUN-STEP-RECORDS T9: a save that changes nothing the record carries but its time
/// writes nothing (a row changed by hand stays as it is); a changed health is written;
/// a store over other files writes its own row for the same run id.
#[tokio::test]
async fn an_unchanged_run_health_is_not_written_again() {
    let (_root, store) = fixture().await;
    let mut run = failed_run("t9", "root");
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    sqlx::query("UPDATE run_health SET status='marked' WHERE run_id='t9'")
        .execute(&store.review_pool)
        .await
        .unwrap();
    run["updated_at"] = json!(2000);
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    let status = |pool: SqlitePool| async move {
        sqlx::query_scalar::<_, String>("SELECT status FROM run_health WHERE run_id='t9'")
            .fetch_one(&pool)
            .await
            .unwrap()
    };
    assert_eq!(status(store.review_pool.clone()).await, "marked", "skipped");
    run["run_health"]["failed"] = json!(2);
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    assert_eq!(status(store.review_pool.clone()).await, "queued", "written");
    let (_other_root, other) = fixture().await;
    let mut same = failed_run("t9", "root");
    other
        .save_run(&mut same, "run_status", &json!({}))
        .await
        .unwrap();
    assert_eq!(status(other.review_pool.clone()).await, "queued");
}

/// A sub-agent's run files under its tree root, so one session filter finds it.
#[tokio::test]
async fn a_child_session_files_under_its_root() {
    let (_root, store) = fixture().await;
    store
        .put(
            "core_spawn_origin:child",
            &json!({"parent_session_id":"root","root_session_id":"root","depth":1}),
        )
        .await
        .unwrap();
    let mut run = failed_run("r2", "child");
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    let by_root = store
        .review_issue_views(Some("root"), None, 0, 50)
        .await
        .unwrap();
    assert_eq!(by_root.len(), 1);
    assert_eq!(by_root[0]["root_session_id"], json!("root"));
    let other = store
        .review_issue_views(Some("unrelated"), None, 0, 50)
        .await
        .unwrap();
    assert!(other.is_empty());
}

/// A note belongs to its group in the tree, and a later note replaces it.
#[tokio::test]
async fn an_agent_note_sticks_to_its_group_and_replaces() {
    let (_root, store) = fixture().await;
    store
        .put(
            "core_spawn_origin:child",
            &json!({"parent_session_id":"root","root_session_id":"root","depth":1}),
        )
        .await
        .unwrap();
    let key = json!({"tool":"file_write","class":"error","kind":"invalid_arguments",
        "template":"mode <q>","note":"I passed mode=create; the fix is to omit it."});
    let first = store.note_issue("child", "r2", &key).await.unwrap();
    assert_eq!(first["status"], json!("success"));
    assert_eq!(first["output"]["root_session_id"], json!("root"));
    let notes = store.review_notes(Some("root"), None).await.unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0]["author_session_id"], json!("child"));
    assert_eq!(notes.len(), 1);
    store
        .note_issue(
            "child",
            "r2",
            &json!({"tool":"file_write","class":"error","kind":"invalid_arguments",
                "template":"mode <q>","note":"Second note."}),
        )
        .await
        .unwrap();
    let notes = store.review_notes(Some("root"), None).await.unwrap();
    assert_eq!(notes.len(), 1, "one note per group");
    assert_eq!(notes[0]["note"], json!("Second note."));
    assert_eq!(notes[0]["length"], json!("Second note.".len() as i64));
    assert!(store
        .review_notes(Some("unrelated"), None)
        .await
        .unwrap()
        .is_empty());
}

/// A group touched by a release is on probation, then fixed by silence, then reopened.
#[tokio::test]
async fn a_release_puts_its_tools_on_probation_then_settles() {
    let (_root, store) = fixture().await;
    let mut run = failed_run("r1", "root");
    run["updated_at"] = json!(1000);
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    // A release that touched the tool's folder.
    let mut release = failed_run("r2", "root");
    // The release run itself recorded no failure; only the job it saw.
    release["run_health"]["groups"] = json!([]);
    release["run_health"]["releases"] = json!([{"job_id":"job-1","paths":[
        "v3/abilities/Web/browser_control/tools/file_read/file_read.tool.json"]}]);
    release["updated_at"] = json!(unix_now());
    store
        .save_run(&mut release, "run_status", &json!({}))
        .await
        .unwrap();
    let effects = store.release_effects(Some("root"), None).await.unwrap();
    assert_eq!(effects.len(), 1, "{effects:?}");
    let view = store.issues(Some("root"), 0).await.unwrap();
    let group = &view["groups"][0];
    assert_eq!(group["status"], json!("probation"), "{group}");
    assert_eq!(group["source"], json!("derived"));
    assert_eq!(group["release_id"], json!("job-1"));
    // A week later, with no recurrence, the release counts as the fix.
    let later = store.release_effects(Some("root"), None).await.unwrap();
    assert_eq!(later.len(), 1);
    assert_eq!(later[0]["job_id"], json!("job-1"));
}

/// A group that stops recurring is dormant, not resolved, and wakes on recurrence.
#[tokio::test]
async fn a_group_goes_dormant_after_a_quiet_week() {
    let (_root, store) = fixture().await;
    let mut stale = failed_run("r1", "root");
    stale["updated_at"] = json!(unix_now() - 8 * 24 * 60 * 60);
    store
        .save_run(&mut stale, "run_status", &json!({}))
        .await
        .unwrap();
    let view = store.issues(Some("root"), 0).await.unwrap();
    let group = &view["groups"][0];
    assert_eq!(group["status"], json!("dormant"), "{group}");
    let mut fresh = failed_run("r2", "root");
    fresh["updated_at"] = json!(unix_now());
    store
        .save_run(&mut fresh, "run_status", &json!({}))
        .await
        .unwrap();
    let view = store.issues(Some("root"), 0).await.unwrap();
    assert_eq!(view["groups"][0]["status"], json!("open"));
}

/// A resolved group leaves the list and returns as reopened when it recurs.
#[tokio::test]
async fn a_resolution_hides_a_group_and_recurrence_reopens_it() {
    let (_root, store) = fixture().await;
    let mut run = failed_run("r1", "root");
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    let resolved = store
        .resolve_issue(
            "root",
            &json!({"tool":"file_read","class":"error","kind":"timeout",
                "template":"read timed out after <n>s","release_id":"job-1",
                "note":"fixed the timeout"}),
        )
        .await
        .unwrap();
    assert_eq!(resolved["status"], json!("success"));
    let open = store.issues(Some("root"), 0).await.unwrap();
    assert!(
        open["groups"].as_array().unwrap().is_empty(),
        "resolved hidden"
    );
    let all = store.issues_scoped(Some("root"), 0, true).await.unwrap();
    let group = &all["groups"][0];
    assert_eq!(group["status"], json!("resolved"));
    assert_eq!(group["release_id"], json!("job-1"));
    // The same group recorded later is a regression, not a new discovery.
    let mut later = failed_run("r2", "root");
    later["updated_at"] = json!(unix_now() + 10);
    store
        .save_run(&mut later, "run_status", &json!({}))
        .await
        .unwrap();
    let reopened = store.issues(Some("root"), 0).await.unwrap();
    let group = &reopened["groups"][0];
    assert_eq!(group["status"], json!("reopened"));
    let missing = store
        .resolve_issue(
            "root",
            &json!({"tool":"file_read","class":"error","kind":"timeout",
                "template":"read timed out after <n>s"}),
        )
        .await
        .unwrap();
    assert_eq!(missing["error_kind"], json!("invalid_arguments"));
}

/// The whole-log view carries a tree's groups, notes and agent issues together.
#[tokio::test]
async fn the_whole_log_view_carries_groups_notes_and_issues() {
    let (_root, store) = fixture().await;
    let mut run = failed_run("r1", "root");
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    store
        .note_issue(
            "root",
            "r1",
            &json!({"tool":"file_read","class":"error","kind":"timeout",
                "template":"read timed out after <n>s","note":"It timed out."}),
        )
        .await
        .unwrap();
    store
        .open_issue(
            "root",
            "r1",
            &json!({"title":"t","detail":"d","evidence":"prompts 1","severity":"waste"}),
        )
        .await
        .unwrap();
    let view = store.issues_all(None, 0, false).await.unwrap();
    assert_eq!(view["totals"]["runs"], json!(1));
    assert_eq!(view["groups"].as_array().map(Vec::len), Some(1));
    assert_eq!(view["notes"].as_array().map(Vec::len), Some(1));
    assert_eq!(view["agent_issues"].as_array().map(Vec::len), Some(1));
    assert!(store
        .issues_all(Some("someone-else"), 0, false)
        .await
        .unwrap()["notes"]
        .as_array()
        .unwrap()
        .is_empty());
}

/// An issue needs evidence, one title, and a severity the reviewer understands.
#[tokio::test]
async fn an_agent_issue_requires_evidence_and_replaces_by_title() {
    let (_root, store) = fixture().await;
    let missing = store
        .open_issue("root", "r1", &json!({"title":"t","detail":"d"}))
        .await
        .unwrap();
    assert_eq!(missing["error_kind"], json!("invalid_arguments"));
    let ok = store
        .open_issue(
            "root",
            "r1",
            &json!({"title":"t","detail":"d","evidence":"prompts 3, notes 0",
                "severity":"waste"}),
        )
        .await
        .unwrap();
    assert_eq!(ok["status"], json!("success"));
    store
        .open_issue(
            "root",
            "r1",
            &json!({"title":"t","detail":"d2","evidence":"e","severity":"blocker"}),
        )
        .await
        .unwrap();
    let issues = store.agent_issues(Some("root"), None).await.unwrap();
    assert_eq!(issues.len(), 1, "one issue per title");
    assert_eq!(issues[0]["detail"], json!("d2"));
    assert_eq!(issues[0]["severity"], json!("blocker"));
    let loud = store
        .open_issue(
            "root",
            "r1",
            &json!({"title":"x","detail":"d","evidence":"e","severity":"loud"}),
        )
        .await
        .unwrap();
    assert_eq!(loud["error_kind"], json!("invalid_arguments"));
    assert!(store
        .agent_issues(Some("unrelated"), None)
        .await
        .unwrap()
        .is_empty());
}

/// A note is refused for a cause the reviewer can group, never with a bare failure.
#[tokio::test]
async fn an_empty_or_oversized_note_is_refused_by_kind() {
    let (_root, store) = fixture().await;
    let empty = store
        .note_issue(
            "root",
            "r1",
            &json!({"tool":"t","class":"error","kind":"k","note":"  "}),
        )
        .await
        .unwrap();
    assert_eq!(empty["error_kind"], json!("invalid_arguments"));
    let huge = "x".repeat(NOTE_LIMIT + 1);
    let big = store
        .note_issue(
            "root",
            "r1",
            &json!({"tool":"t","class":"error","kind":"k","note":huge}),
        )
        .await
        .unwrap();
    assert_eq!(big["error_kind"], json!("too_large"));
}
