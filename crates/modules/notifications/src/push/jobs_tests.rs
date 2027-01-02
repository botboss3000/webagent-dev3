// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;

struct Db {
    _root: tempfile::TempDir,
    pool: SqlitePool,
}

async fn db() -> Db {
    let root = tempfile::tempdir().unwrap();
    let pool = webagent_storage::pool::open_pool(&root.path().join("app.db"), true, false)
        .await
        .unwrap();
    super::super::store::schema(&pool).await.unwrap();
    super::super::store::schema(&pool).await.unwrap();
    Db { _root: root, pool }
}

/// A device that is on, with the given switches off.
async fn device(db: &Db, id: &str, user: &str, service: &str, off: &[&str]) {
    sqlx::query("INSERT OR IGNORE INTO docs(key,value) VALUES(?,x'00')")
        .bind(format!("auth:{id}"))
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO push_device(id,user_id,service,address_digest,sealed,key_id,proof,status,\
         generation,auth_key,auth_expires,created_at,opened_at) \
         VALUES(?,?,?,?,x'00','k','p','on','g',?,5000,100,100)",
    )
    .bind(id)
    .bind(user)
    .bind(service)
    .bind(format!("digest-{id}"))
    .bind(format!("auth:{id}"))
    .execute(&db.pool)
    .await
    .unwrap();
    for switch in off {
        sqlx::query(&format!("UPDATE push_device SET {switch}=0 WHERE id=?"))
            .bind(id)
            .execute(&db.pool)
            .await
            .unwrap();
    }
}

fn staged(kind: Kind, event_at: i64) -> Staged<'static> {
    Staged {
        event_id: "owner:run:r:push:x",
        kind,
        person: "p",
        owner: "owner",
        session_id: "chat",
        run_id: Some("r"),
        event_at,
        expires_at: None,
    }
}

async fn enqueue_now(db: &Db, staged: Staged<'_>, now: i64) -> u64 {
    let mut conn = db.pool.acquire().await.unwrap();
    enqueue(&mut conn, staged, now).await.unwrap()
}

async fn jobs_of(db: &Db, device: &str) -> Vec<(String, String, String)> {
    sqlx::query_as("SELECT kind,place,state FROM push_job WHERE device_id=? ORDER BY id")
        .bind(device)
        .fetch_all(&db.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn jobs_go_to_the_persons_devices_whose_switch_lets_them_through() {
    let db = db().await;
    device(&db, "d1", "p", "google", &[]).await;
    device(&db, "d2", "p", "mozilla", &["needs_you"]).await;
    device(&db, "d3", "someone-else", "google", &[]).await;
    assert_eq!(
        enqueue_now(&db, staged(Kind::Approval, 1_000), 1_000).await,
        1
    );
    assert_eq!(
        jobs_of(&db, "d1").await,
        vec![(
            "push.approval".into(),
            "needs:chat".into(),
            "waiting".into()
        )]
    );
    assert!(jobs_of(&db, "d2").await.is_empty());
    assert!(jobs_of(&db, "d3").await.is_empty());
    // Queued once per device: a repeat adds nothing.
    assert_eq!(
        enqueue_now(&db, staged(Kind::Approval, 1_000), 1_000).await,
        0
    );
    // A completed run is queued while any switch it may end under is on.
    let mut completed = staged(Kind::Completed, 1_000);
    completed.event_id = "owner:run:r:push:completed:1";
    assert_eq!(enqueue_now(&db, completed, 1_000).await, 2);
    // Past its lifetime: not queued.
    let mut late = staged(Kind::Resumed, 1_000);
    late.event_id = "owner:run:r:push:resumed:1";
    assert_eq!(enqueue_now(&db, late, 1_000 + 1_800).await, 0);
    // No device: no job.
    let mut nobody = staged(Kind::Stopped, 1_000);
    nobody.person = "nobody";
    assert_eq!(enqueue_now(&db, nobody, 1_000).await, 0);
}

#[tokio::test]
async fn a_taken_job_is_posted_once_and_needs_you_comes_first() {
    let db = db().await;
    device(&db, "d1", "p", "google", &[]).await;
    let mut stopped = staged(Kind::Stopped, 900);
    stopped.event_id = "e-stopped";
    enqueue_now(&db, stopped, 1_000).await;
    enqueue_now(&db, staged(Kind::Approval, 950), 1_000).await;
    let mut job = take(&db.pool, "google", 1_000).await.unwrap().unwrap();
    assert_eq!(job.kind, "push.approval");
    assert_eq!(job.due_at, 1_000 + LEASE);
    assert!(take(&db.pool, "mozilla", 1_000).await.unwrap().is_none());
    // A second sender that read the same row cannot claim it after the first did.
    let mut copy = job.clone();
    assert!(claim(&db.pool, &mut job, 1_001).await.unwrap());
    assert!(!claim(&db.pool, &mut copy, 1_001).await.unwrap());
    settle(&db.pool, &job, true, "sent", 1_002).await.unwrap();
    // The stale copy cannot change the result.
    settle(&db.pool, &copy, false, "late", 1_003).await.unwrap();
    let state: (String, String) = sqlx::query_as("SELECT state,result FROM push_job WHERE id=?")
        .bind(job.id)
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(state, ("sent".into(), "sent".into()));
    let next = take(&db.pool, "google", 1_002).await.unwrap().unwrap();
    assert_eq!(next.kind, "push.stopped");
    // A job taken but not yet due again is not handed out twice.
    assert!(take(&db.pool, "google", 1_003).await.unwrap().is_none());
    assert_eq!(sent_last_hour(&db.pool, "d1", 1_010).await.unwrap(), (1, 1));
    assert_eq!(
        recent_needs(&db.pool, "d1", 1_010).await.unwrap()[0].place,
        "needs:chat"
    );
    assert_eq!(
        newest_sent(&db.pool, "d1").await.unwrap(),
        Some(("chat".into(), 1_002))
    );
}

#[tokio::test]
async fn later_drops_a_job_after_its_last_attempt() {
    let db = db().await;
    device(&db, "d1", "p", "google", &[]).await;
    enqueue_now(&db, staged(Kind::Stopped, 1_000), 1_000).await;
    let mut job = take(&db.pool, "google", 1_000).await.unwrap().unwrap();
    later(&db.pool, &job, 1_500, 1_000).await.unwrap();
    assert!(take(&db.pool, "google", 1_400).await.unwrap().is_none());
    job = take(&db.pool, "google", 1_500).await.unwrap().unwrap();
    job.attempts = MAX_ATTEMPTS;
    sqlx::query("UPDATE push_job SET attempts=? WHERE id=?")
        .bind(MAX_ATTEMPTS)
        .bind(job.id)
        .execute(&db.pool)
        .await
        .unwrap();
    later(&db.pool, &job, 2_000, 1_500).await.unwrap();
    assert_eq!(jobs_of(&db, "d1").await[0].2, "dropped");
}

#[tokio::test]
async fn an_ended_device_gets_one_last_message_per_place() {
    let db = db().await;
    device(&db, "d1", "p", "google", &[]).await;
    enqueue_now(&db, staged(Kind::Approval, 1_000), 1_000).await;
    let mut job = take(&db.pool, "google", 1_000).await.unwrap().unwrap();
    assert!(claim(&db.pool, &mut job, 1_000).await.unwrap());
    settle(&db.pool, &job, true, "sent", 1_000).await.unwrap();
    let mut other = staged(Kind::Stopped, 1_000);
    other.event_id = "e2";
    enqueue_now(&db, other, 1_000).await;
    let mut tx = db.pool.begin().await.unwrap();
    assert!(super::super::store::end_with_message(
        &mut tx,
        "d1",
        super::super::End::Revoked,
        1_100
    )
    .await
    .unwrap());
    tx.commit().await.unwrap();
    let jobs = jobs_of(&db, "d1").await;
    assert_eq!(jobs[1].2, "dropped", "the waiting stop is dropped");
    assert_eq!(
        jobs[2],
        ("ending".into(), "needs:chat".into(), "waiting".into())
    );
    assert_eq!(jobs.len(), 3);
    // A changed account always gets one, at the device's own place.
    device(&db, "d2", "p", "google", &[]).await;
    let mut tx = db.pool.begin().await.unwrap();
    super::super::store::end_with_message(&mut tx, "d2", super::super::End::AccountChanged, 1_100)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        jobs_of(&db, "d2").await,
        vec![("ending".into(), "device".into(), "waiting".into())]
    );
    // Signing out sends none.
    device(&db, "d3", "p", "google", &[]).await;
    let mut tx = db.pool.begin().await.unwrap();
    super::super::store::end_sign_in(&mut tx, "auth:d3", super::super::End::SignedOut)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(jobs_of(&db, "d3").await.is_empty());
}

#[tokio::test]
async fn the_hourly_clean_up_ends_revoked_and_unused_devices() {
    let db = db().await;
    let now = 100 + UNUSED_AFTER + 10;
    device(&db, "old", "p", "google", &[]).await;
    device(&db, "quiet", "p", "google", &[]).await;
    device(&db, "revoked", "p", "google", &[]).await;
    sqlx::query("UPDATE push_device SET opened_at=? WHERE id='quiet'")
        .bind(now - LAST_CALL_AFTER - 10)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE push_device SET opened_at=?,auth_expires=? WHERE id='revoked'")
        .bind(now)
        .bind(now + 100)
        .execute(&db.pool)
        .await
        .unwrap();
    // `quiet` was opened under another sign-in since the caller looked, so it is not ended.
    let gone = [
        ("revoked".to_owned(), "auth:revoked".to_owned()),
        ("quiet".to_owned(), "auth:earlier".to_owned()),
    ];
    assert_eq!(
        signed_in_devices(&db.pool, now).await.unwrap(),
        [(
            "revoked".to_owned(),
            "auth:revoked".to_owned(),
            "p".to_owned()
        )]
    );
    let done = clean_up(&db.pool, &gone, now).await.unwrap();
    assert_eq!(done.revoked, 1);
    assert_eq!(done.last_calls, 1);
    assert_eq!(done.unused, vec![("p".to_owned(), "old".to_owned())]);
    assert_eq!(jobs_of(&db, "quiet").await[0].0, LAST_CALL);
    // The last call is queued once.
    assert_eq!(
        clean_up(&db.pool, &[], now + 3600)
            .await
            .unwrap()
            .last_calls,
        0
    );
    let reason: Option<String> =
        sqlx::query_scalar("SELECT end_reason FROM push_device WHERE id='revoked'")
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(reason.as_deref(), Some("revoked"));
    // Thirty days later the ended rows go.
    clean_up(&db.pool, &[], now + UNUSED_AFTER + 10)
        .await
        .unwrap();
    let left: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM push_device WHERE id IN('old','revoked')")
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn the_series_rule_sees_a_later_held_result() {
    let db = db().await;
    device(&db, "d1", "p", "google", &[]).await;
    let mut first = staged(Kind::Completed, 1_000);
    first.event_id = "e1";
    let mut second = staged(Kind::Completed, 1_050);
    second.event_id = "e2";
    enqueue_now(&db, first, 1_000).await;
    enqueue_now(&db, second, 1_050).await;
    let job = take(&db.pool, "google", 1_100).await.unwrap().unwrap();
    assert_eq!(job.event_id, "e1");
    assert!(later_in_series(&db.pool, &job).await.unwrap());
}

#[tokio::test]
async fn a_group_takes_every_waiting_job_of_its_kind_and_remembers_what_it_sent() {
    let db = db().await;
    device(&db, "d1", "p", "google", &[]).await;
    let mut a = staged(Kind::Limited, 1_000);
    a.event_id = "e-a";
    a.session_id = "chat-a";
    let mut b = staged(Kind::Limited, 1_010);
    b.event_id = "e-b";
    b.session_id = "chat-b";
    enqueue_now(&db, a, 1_000).await;
    enqueue_now(&db, b, 1_010).await;
    // Chat A's job is due; chat B's is still waiting for its own later look.
    let job = take(&db.pool, "google", 1_005).await.unwrap().unwrap();
    assert_eq!(job.session_id.as_deref(), Some("chat-a"));
    sqlx::query("UPDATE push_job SET due_at=9000 WHERE session_id='chat-b'")
        .execute(&db.pool)
        .await
        .unwrap();
    let group = take_group(&db.pool, &job, 1_005).await.unwrap();
    assert_eq!(group.len(), 1);
    assert_eq!(group[0].session_id.as_deref(), Some("chat-b"));
    // What a grouped notice sent is found again for the next one of its kind.
    let mut job = job;
    assert!(claim(&db.pool, &mut job, 1_006).await.unwrap());
    settle(&db.pool, &job, true, "sent", 1_007).await.unwrap();
    let sent = sent_in_group(&db.pool, &job, 0).await.unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].session_id.as_deref(), Some("chat-a"));
    assert!(sent_in_group(&db.pool, &job, 1_007)
        .await
        .unwrap()
        .is_empty());
}

/// One person's chats on their own agent and on somebody else's wait in two notifications: only
/// the first may offer credit. The one that says a chat went on takes the place of its own.
#[tokio::test]
async fn waits_for_a_balance_are_grouped_by_who_pays() {
    let db = db().await;
    device(&db, "d1", "p", "google", &[]).await;
    for (event_id, chat) in [
        ("p:run:a:push:balance-owner:1", "chat-a"),
        ("p:run:b:push:balance-owner:1", "chat-b"),
        ("p:run:c:push:balance:1", "chat-c"),
        ("p:run:d:push:limited:1", "chat-d"),
    ] {
        let mut event = staged(Kind::Limited, 1_000);
        event.event_id = event_id;
        event.session_id = chat;
        enqueue_now(&db, event, 1_000).await;
        // The same number is never told twice.
        let mut again = staged(Kind::Limited, 1_000);
        again.event_id = event_id;
        again.session_id = chat;
        enqueue_now(&db, again, 1_000).await;
    }
    let mut sizes = Vec::new();
    for _ in 0..3 {
        let mut job = take(&db.pool, "google", 1_005).await.unwrap().unwrap();
        let group = take_group(&db.pool, &job, 1_005).await.unwrap();
        assert!(claim(&db.pool, &mut job, 1_006).await.unwrap());
        settle(&db.pool, &job, true, "sent", 1_007).await.unwrap();
        for mut member in group.clone() {
            assert!(claim(&db.pool, &mut member, 1_006).await.unwrap());
            settle(&db.pool, &member, true, "sent", 1_007)
                .await
                .unwrap();
        }
        assert_eq!(
            sent_in_group(&db.pool, &job, 0).await.unwrap().len(),
            group.len() + 1
        );
        sizes.push((job.place.clone(), group.len() + 1));
    }
    sizes.sort();
    let expected = [("balance", 1), ("balance-owner", 2), ("limit", 1)];
    assert_eq!(
        sizes,
        expected.map(|(place, count)| (place.to_owned(), count))
    );
    assert_eq!(
        place(
            Kind::Resumed,
            "chat-a",
            "p:run:a:push:resumed-balance-owner:1"
        ),
        "balance-owner"
    );
}

#[tokio::test]
async fn the_hourly_count_holds_ordinary_notices_and_questions_as_needs_you() {
    let db = db().await;
    device(&db, "d1", "p", "google", &[]).await;
    let mut stopped = staged(Kind::Stopped, 1_000);
    stopped.event_id = "e-stopped";
    let mut completed = staged(Kind::Completed, 1_000);
    completed.event_id = "e-completed";
    assert_eq!(enqueue_now(&db, stopped, 1_000).await, 1);
    assert_eq!(enqueue_now(&db, completed, 1_000).await, 1);
    for _ in 0..2 {
        let mut job = take(&db.pool, "google", 1_000).await.unwrap().unwrap();
        assert!(!job.urgent);
        if job.kind == "push.completed" {
            // The sender found the completed run asks the person something.
            set_needs_you(&db.pool, &mut job).await.unwrap();
            assert!(job.urgent);
        }
        assert!(claim(&db.pool, &mut job, 1_001).await.unwrap());
        settle(&db.pool, &job, true, "sent", 1_002).await.unwrap();
    }
    // Both count against the device's hour; the question also as Needs you.
    assert_eq!(sent_last_hour(&db.pool, "d1", 1_010).await.unwrap(), (2, 1));
    // An hour later neither counts.
    assert_eq!(
        sent_last_hour(&db.pool, "d1", 1_002 + 3600).await.unwrap(),
        (0, 0)
    );
}

#[tokio::test]
async fn model_problem_jobs_go_to_on_devices_with_the_sixth_switch_once_per_outage() {
    use crate::push::model;
    let db = db().await;
    device(&db, "d1", "p", "google", &[]).await;
    device(&db, "d2", "p", "mozilla", &["model_problem"]).await;
    device(&db, "d3", "other", "apple", &[]).await;
    let target = "own\u{1f}c\u{1f}model";
    assert_eq!(
        model::enqueue_problem(&db.pool, target, 1_000, "p", 1_000)
            .await
            .unwrap(),
        1
    );
    // The same outage again queues nothing.
    assert_eq!(
        model::enqueue_problem(&db.pool, target, 1_000, "p", 1_000)
            .await
            .unwrap(),
        0
    );
    let job = take(&db.pool, "google", 1_000).await.unwrap().unwrap();
    assert_eq!(job.kind, "push.model");
    assert_eq!(job.target.as_deref(), Some(target));
    assert_eq!(job.outage, Some(1_000));
    assert_eq!(job.place, model::place(target));
    assert_eq!(job.event_id, model::event_id(target, 1_000));
    assert!(!job.urgent);
    assert!(take(&db.pool, "mozilla", 1_000).await.unwrap().is_none());
    assert!(take(&db.pool, "apple", 1_000).await.unwrap().is_none());
    // A new outage of the same target is a new job.
    assert_eq!(
        model::enqueue_problem(&db.pool, target, 2_000, "p", 2_000)
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn message_jobs_wait_a_little_and_follow_the_seventh_switch() {
    use crate::push::message;
    let db = db().await;
    device(&db, "d1", "p", "google", &[]).await;
    device(&db, "d2", "p", "mozilla", &["messages"]).await;
    device(&db, "d3", "quiet", "apple", &["messages"]).await;
    assert_eq!(message::listeners(&db.pool).await.unwrap(), ["p"]);
    let mut conn = db.pool.acquire().await.unwrap();
    for queued in [1, 0] {
        assert_eq!(
            message::enqueue(&mut conn, "p", "c1", 7, 1_000)
                .await
                .unwrap(),
            queued
        );
    }
    drop(conn);
    // Whoever has the conversation open reads it meanwhile.
    let due = 1_000 + message::WAIT;
    assert!(take(&db.pool, "google", due - 1).await.unwrap().is_none());
    let job = take(&db.pool, "google", due).await.unwrap().unwrap();
    assert_eq!(job.event_kind(), Some(Kind::Message));
    assert_eq!(job.target.as_deref(), Some("c1"));
    assert_eq!(job.place, "message:c1");
    assert_eq!(message::number_of(&job.event_id), Some(7));
    assert_eq!(job.expires_at, 1_000 + 24 * 3600);
}

/// What stands at one place is counted while its entries are unread, and closed once all are read.
#[tokio::test]
async fn a_place_is_over_once_its_entries_are_read() {
    let db = db().await;
    crate::agent_news::schema(&db.pool).await.unwrap();
    device(&db, "d", "p", "google", &[]).await;
    for event in ["e1", "e2"] {
        let one = Staged {
            event_id: event,
            ..staged(Kind::Stopped, 100)
        };
        enqueue_now(&db, one, 100).await;
        let mut conn = db.pool.acquire().await.unwrap();
        crate::agent_news::enqueue(&mut conn, one, "a")
            .await
            .unwrap();
    }
    sqlx::query("UPDATE push_job SET state='sent',place='agent:failed:a',done_at=110")
        .execute(&db.pool)
        .await
        .unwrap();
    let count = || unread_at_place(&db.pool, "d", "agent:failed:a", 120);
    assert_eq!(count().await.unwrap(), 2);
    for (event, left, closed) in [("e1", 1, 0), ("e2", 0, 1)] {
        sqlx::query("UPDATE agent_news SET read_at=115 WHERE event_id=?")
            .bind(event)
            .execute(&db.pool)
            .await
            .unwrap();
        assert_eq!(count().await.unwrap(), left);
        assert_eq!(read_places(&db.pool, "d", 120).await.unwrap().len(), closed);
    }
}

/// A question and a reminder are over once read; an approval waits until it is decided.
#[tokio::test]
async fn a_read_question_or_reminder_closes_and_a_read_approval_does_not() {
    let db = db().await;
    crate::agent_news::schema(&db.pool).await.unwrap();
    device(&db, "d", "p", "google", &[]).await;
    for (kind, event, place, urgent) in [
        (Kind::Completed, "q1", "chat:q", 1),
        (Kind::Approval, "a1", "needs:a", 1),
        (Kind::Completed, "f1", "chat:f", 0),
    ] {
        let one = Staged {
            event_id: event,
            ..staged(kind, 100)
        };
        enqueue_now(&db, one, 100).await;
        let mut conn = db.pool.acquire().await.unwrap();
        crate::agent_news::enqueue(&mut conn, one, "a")
            .await
            .unwrap();
        drop(conn);
        sqlx::query(
            "UPDATE push_job SET state='sent',done_at=110,place=?,urgent=? WHERE event_id=?",
        )
        .bind(place)
        .bind(urgent)
        .bind(event)
        .execute(&db.pool)
        .await
        .unwrap();
    }
    // What was sent about `f1` is its reminder.
    sqlx::query(
        "UPDATE push_job SET kind='push.reminder',place='remind:f',event_id='remind:'|| \
         (SELECT id FROM agent_news WHERE event_id='f1')||':105' WHERE event_id='f1'",
    )
    .execute(&db.pool)
    .await
    .unwrap();
    assert!(read_places(&db.pool, "d", 120).await.unwrap().is_empty());
    sqlx::query("UPDATE agent_news SET read_at=115")
        .execute(&db.pool)
        .await
        .unwrap();
    let mut closed = read_places(&db.pool, "d", 120).await.unwrap();
    closed.sort();
    assert_eq!(closed, ["chat:q", "remind:f"]);
}

/// A chat's place shows only its newest notification, so an older unread one there does not keep
/// it open, and an older read one does not close it.
#[tokio::test]
async fn a_chats_place_closes_by_its_newest_notification() {
    let db = db().await;
    crate::agent_news::schema(&db.pool).await.unwrap();
    device(&db, "d", "p", "google", &[]).await;
    for (event, done) in [("e1", 110), ("e2", 111)] {
        let one = Staged {
            event_id: event,
            ..staged(Kind::Completed, 100)
        };
        enqueue_now(&db, one, 100).await;
        let mut conn = db.pool.acquire().await.unwrap();
        crate::agent_news::enqueue(&mut conn, one, "a")
            .await
            .unwrap();
        drop(conn);
        sqlx::query("UPDATE push_job SET state='sent',place='chat:c',done_at=? WHERE event_id=?")
            .bind(done)
            .bind(event)
            .execute(&db.pool)
            .await
            .unwrap();
    }
    for (read, closed) in [("e1", 0), ("e2", 1)] {
        sqlx::query("UPDATE agent_news SET read_at=CASE event_id WHEN ? THEN 115 END")
            .bind(read)
            .execute(&db.pool)
            .await
            .unwrap();
        assert_eq!(read_places(&db.pool, "d", 120).await.unwrap().len(), closed);
    }
}
