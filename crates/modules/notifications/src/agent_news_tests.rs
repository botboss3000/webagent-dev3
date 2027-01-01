// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use crate::push::events::Kind;

async fn pool() -> SqlitePool {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    schema(&pool).await.unwrap();
    pool
}

async fn add(pool: &SqlitePool, person: &str, event: &str, chat: &str, agent: &str, at: i64) {
    let staged = Staged {
        event_id: event,
        kind: Kind::Stopped,
        person,
        owner: "owner",
        session_id: chat,
        run_id: Some("r"),
        event_at: at,
        expires_at: None,
    };
    let mut conn = pool.acquire().await.unwrap();
    enqueue(&mut conn, staged, agent).await.unwrap();
}

/// Adds an entry and gives it its text.
async fn shown(pool: &SqlitePool, person: &str, event: &str, chat: &str, agent: &str, at: i64) {
    add(pool, person, event, chat, agent, at).await;
    let row = take(pool, at).await.unwrap().unwrap();
    show(pool, &row, "failed", agent, b"sealed", None)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_row_waits_for_its_text_and_is_taken_by_one() {
    let pool = pool().await;
    add(&pool, "p", "e1", "c", "a", 100).await;
    add(&pool, "p", "e1", "c", "a", 100).await;
    assert_eq!(next_due(&pool).await.unwrap(), Some(100));
    assert_eq!(take(&pool, 99).await.unwrap(), None);
    let row = take(&pool, 100).await.unwrap().unwrap();
    assert_eq!(
        (row.kind.as_str(), row.owner.as_str()),
        ("push.stopped", "owner")
    );
    assert_eq!(take(&pool, 100).await.unwrap(), None);
    // Nothing is listed or counted before the text is there.
    assert!(list(&pool, "p", Filter::default(), 10)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(unread(&pool, "p").await.unwrap(), 0);
    later(&pool, &row, 105).await.unwrap();
    let row = take(&pool, 105).await.unwrap().unwrap();
    show(&pool, &row, "failed", "a", b"sealed", None)
        .await
        .unwrap();
    assert_eq!(unread(&pool, "p").await.unwrap(), 1);
    assert_eq!(next_due(&pool).await.unwrap(), None);
    // A late second answer changes nothing.
    drop_row(&pool, &row).await.unwrap();
    assert_eq!(unread(&pool, "p").await.unwrap(), 1);
}

#[tokio::test]
async fn a_row_that_cannot_be_decided_goes_after_its_last_attempt() {
    let pool = pool().await;
    add(&pool, "p", "e1", "c", "a", 0).await;
    for _ in 0..MAX_ATTEMPTS {
        let row = take(&pool, 0).await.unwrap().unwrap();
        later(&pool, &row, 0).await.unwrap();
    }
    assert_eq!(take(&pool, 0).await.unwrap(), None);
}

#[tokio::test]
async fn entries_are_filtered_and_only_ones_own_are_read() {
    let pool = pool().await;
    shown(&pool, "p", "e1", "c1", "a", 1).await;
    shown(&pool, "p", "e2", "c2", "b", 2).await;
    shown(&pool, "q", "e3", "c1", "a", 3).await;
    let ids = |entries: Vec<Entry>| entries.iter().map(|one| one.id).collect::<Vec<_>>();
    let all = ids(list(&pool, "p", Filter::default(), 10).await.unwrap());
    assert_eq!(all.len(), 2);
    assert!(all[0] > all[1]);
    let of_b = Filter {
        agent: Some("b"),
        ..Filter::default()
    };
    assert_eq!(ids(list(&pool, "p", of_b, 10).await.unwrap()), [all[0]]);
    let older = Filter {
        before: Some(all[0]),
        ..Filter::default()
    };
    assert_eq!(ids(list(&pool, "p", older, 10).await.unwrap()), [all[1]]);
    let finished = Filter {
        kind: Some("finished"),
        ..Filter::default()
    };
    assert!(list(&pool, "p", finished, 10).await.unwrap().is_empty());

    assert_eq!(
        mark_read(&pool, "q", Which::One(Named::Id(all[0])), 9)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        mark_read(&pool, "p", Which::Agent("b"), 9).await.unwrap(),
        1
    );
    let new = Filter {
        unread: true,
        ..Filter::default()
    };
    assert_eq!(ids(list(&pool, "p", new, 10).await.unwrap()), [all[1]]);
    assert_eq!(mark_read(&pool, "p", Which::All, 9).await.unwrap(), 1);
    assert_eq!(unread(&pool, "q").await.unwrap(), 1);
}

#[tokio::test]
async fn looking_at_the_chat_afterwards_reads_its_entries() {
    let pool = pool().await;
    shown(&pool, "news-p", "e1", "c1", "a", 100).await;
    shown(&pool, "news-p", "e2", "c2", "a", 100).await;
    presence::seen_at("news-p", "c1", None, 100 + READ_AFTER - 1);
    mark_looked(&pool, "news-p", 110).await.unwrap();
    assert_eq!(unread(&pool, "news-p").await.unwrap(), 2);
    presence::seen_at("news-p", "c1", None, 100 + READ_AFTER);
    mark_looked(&pool, "news-p", 110).await.unwrap();
    let left = list(
        &pool,
        "news-p",
        Filter {
            unread: true,
            ..Filter::default()
        },
        10,
    )
    .await
    .unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].session_id, "c2");
}

#[tokio::test]
async fn old_surplus_and_deleted_things_go() {
    let pool = pool().await;
    for n in 0..KEEP_ROWS + 2 {
        shown(&pool, "p", &format!("e{n}"), "c", "a", 5).await;
    }
    assert_eq!(unread(&pool, "p").await.unwrap(), KEEP_ROWS);
    clean_up(&pool, 5 + KEEP).await.unwrap();
    assert_eq!(unread(&pool, "p").await.unwrap(), KEEP_ROWS);
    clean_up(&pool, 6 + KEEP).await.unwrap();
    assert_eq!(unread(&pool, "p").await.unwrap(), 0);

    for (person, chat, agent) in [
        ("p", "c1", "a"),
        ("p", "c2", "b"),
        ("p", "c3", "c"),
        ("q", "c4", "c"),
    ] {
        shown(&pool, person, chat, chat, agent, 5).await;
    }
    let mut conn = pool.acquire().await.unwrap();
    forget_chat(&mut conn, "c1").await.unwrap();
    forget_agent(&mut conn, "b").await.unwrap();
    forget_person(&mut conn, "q").await.unwrap();
    drop(conn);
    assert_eq!(unread(&pool, "q").await.unwrap(), 0);
    assert_eq!(unread(&pool, "p").await.unwrap(), 1);
    lost_chat(&pool, "p", "c3").await.unwrap();
    assert_eq!(unread(&pool, "p").await.unwrap(), 0);
}

#[tokio::test]
async fn a_reminder_makes_an_entry_new_again_at_its_time() {
    let pool = pool().await;
    crate::push::store::schema(&pool).await.unwrap();
    shown(&pool, "p", "e1", "c", "a", 100).await;
    let id = list(&pool, "p", Filter::default(), 1).await.unwrap()[0].id;
    assert!(!remind(&pool, "q", Named::Id(id), 500, 200).await.unwrap());
    assert!(remind(&pool, "p", Named::of_event("e1"), 500, 200)
        .await
        .unwrap());
    assert_eq!(unread(&pool, "p").await.unwrap(), 0);
    assert_eq!(next_due(&pool).await.unwrap(), Some(500));
    assert!(due_reminders(&pool, 499).await.unwrap().is_empty());
    let due = due_reminders(&pool, 500).await.unwrap();
    assert_eq!((due[0].0.as_str(), due[0].1.id), ("failed", id));
    bring_back(&pool, &due[0].1, 500).await.unwrap();
    let entry = one(&pool, "p", id).await.unwrap().unwrap();
    assert!(entry.reminded && entry.read_at.is_none());
    assert!(one(&pool, "q", id).await.unwrap().is_none());
    assert_eq!(next_due(&pool).await.unwrap(), None);
    // The look before the reminder is not a look at the reminder.
    presence::seen_at("p", "c", None, 300);
    mark_looked(&pool, "p", 510).await.unwrap();
    assert_eq!(unread(&pool, "p").await.unwrap(), 1);
    // The reminder's own notification can be put away again.
    let event = format!("remind:{id}:500");
    assert_eq!(reminder_of(&event), Some(id));
    assert!(remind(&pool, "p", Named::of_event(&event), 900, 600)
        .await
        .unwrap());
    move_reminder(&pool, id, None).await.unwrap();
    assert_eq!(next_due(&pool).await.unwrap(), None);
}
