//! The issue tracker's side of the build audit: tells the broker which docs pages have an open
//! issue, and closes the issues a live release fixed (`docs/build-audit/records.md`).
use super::Host;
use crate::App;
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use webagent_issue_reporting::Issues;

/// How often the open docs issues are read.
const READ_EVERY: Duration = Duration::from_secs(60);

/// When the open docs issues were last read, and what the broker last accepted.
#[derive(Default)]
pub(super) struct DocsReport {
    read: Option<Instant>,
    sent: Option<Value>,
}

impl DocsReport {
    /// Whether the tracker is due to be read; remembers that it was.
    fn due(&mut self, now: Instant) -> bool {
        let due = self
            .read
            .is_none_or(|read| now.duration_since(read) >= READ_EVERY);
        if due {
            self.read = Some(now);
        }
        due
    }
}

/// Sends the broker the open issues about docs pages, which it shows to builders and auditors: once after a
/// start, then only when they changed. The broker keeps the list, and a request without news would count as use
/// and keep it from sleeping.
pub(super) async fn report_docs_issues(app: &App, report: &mut DocsReport) -> anyhow::Result<()> {
    if !report.due(Instant::now()) {
        return Ok(());
    }
    let issues = Issues::open(&app.store.root)
        .await?
        .docs_page_issues()
        .await?;
    if report.sent.as_ref() != Some(&issues) {
        ask(app, json!({"action": "docs_issues", "issues": issues})).await?;
        report.sent = Some(issues);
    }
    Ok(())
}

/// Closes one issue a live release fixed and tells the broker, which then stops listing it.
pub(super) async fn resolve_fixed(app: &App, item: &Value) -> anyhow::Result<()> {
    let tracker = Issues::open(&app.store.root).await?;
    let (occurrence_id, entry) = close_fixed(&tracker, item).await?;
    ask(
        app,
        json!({"action": "feedback_filed", "occurrence_id": occurrence_id, "issue_entry": entry}),
    )
    .await
}

/// Resolves the issue `item` names. A deferred one stays deferred and gets the note as a comment, because putting it
/// off was a person's choice; one already closed, or that does not exist, is left alone.
async fn close_fixed<'a>(tracker: &Issues, item: &'a Value) -> anyhow::Result<(&'a str, i64)> {
    let (Some(occurrence_id), Some(entry), Some(note)) = (
        item["occurrence_id"].as_str(),
        item["entry"].as_i64(),
        item["note"].as_str(),
    ) else {
        anyhow::bail!("Fixed issue has no occurrence id, entry or note");
    };
    let answer = tracker.resolve(&[entry], "resolved", "", note).await?;
    if let Some(skipped) = answer["skip_reasons"].get(0) {
        tracing::warn!(entry, reason = %skipped["reason"], "Issue fixed by a release was not open");
        let found = tracker.get(entry).await?.unwrap_or_default();
        if found["entry"]["status"] == "deferred" {
            tracker.comment(entry, note, "build audit").await?;
        }
    }
    Ok((occurrence_id, entry))
}

/// When the work attempt exchange last ran, the broker events applied since then, and the notes
/// for tasks that named issues they could not claim.
#[derive(Default)]
pub(super) struct AttemptsReport {
    read: Option<Instant>,
    acked: Vec<Value>,
    unclaimed: Vec<Value>,
    /// The last number given to an unclaimed note, counting down from 0.
    last_note: i64,
}

/// At most this many unposted notes wait for the next exchange (the broker takes 500 in one).
const NOTES_KEPT: usize = 200;

impl AttemptsReport {
    /// Keep the sent notes the broker did not name in `noted` and add `new` ones, each numbered
    /// below zero so it never meets a real attempt.
    fn keep_unposted(&mut self, noted: &[i64], new: Vec<Value>) {
        self.unclaimed
            .retain(|note| !note["attempt"].as_i64().is_some_and(|n| noted.contains(&n)));
        for mut note in new {
            self.last_note -= 1;
            note["attempt"] = json!(self.last_note);
            self.unclaimed.push(note);
        }
        let extra = self.unclaimed.len().saturating_sub(NOTES_KEPT);
        self.unclaimed.drain(..extra);
    }
}

/// Once a minute: sweeps lapsed work attempts, then tells the broker which tasks hold attempts,
/// the notes for their owners (takeovers, issues not claimed) and the events applied last time, and applies its answer
/// (which tasks are open or changed something, and new begin/released/ended events). An older
/// broker refuses the action: the attempts then keep only their own leases.
pub(super) async fn exchange_attempts(
    app: &App,
    report: &mut AttemptsReport,
) -> anyhow::Result<()> {
    let now = Instant::now();
    if report
        .read
        .is_some_and(|read| now.duration_since(read) < READ_EVERY)
    {
        return Ok(());
    }
    report.read = Some(now);
    let tracker = Issues::open(&app.store.root).await?;
    tracker.sweep_if_due().await?;
    let request = tracker.broker_request().await?;
    let mut notes = request["notes"].as_array().cloned().unwrap_or_default();
    // Taken out while the request runs: if it fails, the events come back and their notes with them.
    let sent = std::mem::take(&mut report.unclaimed);
    notes.extend(sent.iter().cloned());
    let answer = webagent_administration_host::dashboard::audit(
        &Host(app),
        json!({"action": "issue_attempts", "tasks": request["tasks"], "notes": notes,
               "acked": std::mem::take(&mut report.acked)}),
    )
    .await
    .map_err(|error| anyhow::anyhow!(error.1))?;
    take_answer(&tracker, report, sent, &answer).await
}

/// Keep the sent notes the broker refused, then apply its answer. The notes are settled before
/// the database work, so a failure there neither drops a refused note nor repeats a posted one.
async fn take_answer(
    tracker: &Issues,
    report: &mut AttemptsReport,
    sent: Vec<Value>,
    answer: &Value,
) -> anyhow::Result<()> {
    // Only the notes the broker posted (or can never post) stop; the rest go again next minute.
    let noted: Vec<i64> = answer["noted"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .collect();
    report.unclaimed = sent;
    report.keep_unposted(&noted, Vec::new());
    tracker.broker_report(answer, &noted).await?;
    let events = answer["events"].as_array().cloned().unwrap_or_default();
    let (acked, unclaimed) = tracker.broker_events(&events).await?;
    report.acked = acked;
    report.keep_unposted(&[], unclaimed);
    Ok(())
}

async fn ask(app: &App, request: Value) -> anyhow::Result<()> {
    webagent_administration_host::dashboard::audit(&Host(app), request)
        .await
        .map_err(|error| anyhow::anyhow!(error.1))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{close_fixed, take_answer, AttemptsReport, DocsReport, NOTES_KEPT, READ_EVERY};
    use serde_json::json;
    use std::time::Instant;
    use webagent_issue_reporting::Issues;

    #[test]
    fn a_note_the_board_did_not_take_goes_out_again() {
        let mut report = AttemptsReport::default();
        report.keep_unposted(&[], vec![json!({"text": "a"}), json!({"text": "b"})]);
        assert_eq!(report.unclaimed[0]["attempt"], -1);
        assert_eq!(report.unclaimed[1]["attempt"], -2);
        // Only "a" was posted: "b" stays under its number and a new note gets the next one.
        report.keep_unposted(&[-1, 7], vec![json!({"text": "c"})]);
        assert_eq!(
            report.unclaimed,
            vec![
                json!({"text": "b", "attempt": -2}),
                json!({"text": "c", "attempt": -3})
            ]
        );
        report.keep_unposted(&[], vec![json!({"text": "d"}); NOTES_KEPT]);
        assert_eq!(report.unclaimed.len(), NOTES_KEPT);
        assert_eq!(report.unclaimed[0]["text"], "d");
    }

    #[tokio::test]
    async fn a_failed_database_write_keeps_refused_notes_and_drops_posted_ones() {
        let folder = tempfile::tempdir().unwrap();
        let tracker = Issues::open(folder.path()).await.unwrap();
        let sent = vec![
            json!({"text": "posted", "attempt": -1}),
            json!({"text": "refused", "attempt": -2}),
        ];
        let begin = json!({"id": "t1:begin", "task": "t1", "event": "begin", "issues": [999]});
        let mut report = AttemptsReport {
            last_note: -2,
            ..Default::default()
        };
        let answer = json!({"noted": [-1], "events": [begin]});
        take_answer(&tracker, &mut report, sent.clone(), &answer)
            .await
            .unwrap();
        assert_eq!(report.acked, vec![json!("t1:begin")]);
        assert_eq!(report.unclaimed.len(), 2);
        assert_eq!(report.unclaimed[0], sent[1]);
        assert_eq!(report.unclaimed[1]["attempt"], -3);

        let path = folder.path().join("db/issues.db");
        let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", path.display()))
            .await
            .unwrap();
        sqlx::query("DROP TABLE work_attempts")
            .execute(&pool)
            .await
            .unwrap();
        // The first answer fails in broker_report, the second one in broker_events.
        for (failing, refused) in [
            (
                json!({"noted": [-1], "tasks": {"t1": {"open": true}}}),
                vec![sent[1].clone()],
            ),
            (json!({"noted": [], "events": [begin]}), sent.clone()),
        ] {
            let mut report = AttemptsReport::default();
            assert!(take_answer(&tracker, &mut report, sent.clone(), &failing)
                .await
                .is_err());
            assert_eq!(report.unclaimed, refused);
            assert!(report.acked.is_empty());
        }
    }

    #[test]
    fn the_list_is_read_once_a_minute() {
        let start = Instant::now();
        let mut report = DocsReport::default();
        assert!(report.due(start) && !report.due(start + READ_EVERY / 2));
        assert!(report.due(start + READ_EVERY));
    }

    #[tokio::test]
    async fn a_fixed_issue_is_closed_once_and_a_closed_one_keeps_its_note() {
        let folder = tempfile::tempdir().unwrap();
        let tracker = Issues::open(folder.path()).await.unwrap();
        let args = serde_json::from_value(json!({
            "action": "submit", "kind": "bug", "feature": "Files", "title": "File stays open",
            "symptom": "The file is never closed", "evidence": "src/b.rs",
        }))
        .unwrap();
        let filed = tracker.submit(&args, "", "admin").await.unwrap().unwrap();
        let entry = filed["entry"].as_i64().unwrap();
        let item = |note: &str| json!({"occurrence_id": "aud-1!0", "entry": entry, "note": note});
        for note in ["Fixed by task a", "Fixed by task b"] {
            assert_eq!(
                close_fixed(&tracker, &item(note)).await.unwrap(),
                ("aud-1!0", entry)
            );
        }
        let kept = tracker.get(entry).await.unwrap().unwrap().to_string();
        assert!(kept.contains("Fixed by task a") && !kept.contains("Fixed by task b"));
        assert!(close_fixed(&tracker, &json!({"entry": entry}))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn a_deferred_issue_keeps_its_status_and_gets_the_note_and_a_missing_one_is_settled() {
        let folder = tempfile::tempdir().unwrap();
        let tracker = Issues::open(folder.path()).await.unwrap();
        let args = serde_json::from_value(json!({
            "action": "submit", "kind": "bug", "feature": "Files", "title": "File stays open",
            "symptom": "The file is never closed", "evidence": "src/b.rs",
        }))
        .unwrap();
        let filed = tracker.submit(&args, "", "admin").await.unwrap().unwrap();
        let entry = filed["entry"].as_i64().unwrap();
        tracker.set_status(&[entry], "deferred").await.unwrap();
        for number in [entry, 999] {
            let item =
                json!({"occurrence_id": "aud-1!0", "entry": number, "note": "Fixed by task a"});
            assert_eq!(close_fixed(&tracker, &item).await.unwrap().1, number);
        }
        let kept = tracker.get(entry).await.unwrap().unwrap();
        assert_eq!(kept["entry"]["status"], "deferred");
        assert!(kept.to_string().contains("Fixed by task a"));
    }
}
