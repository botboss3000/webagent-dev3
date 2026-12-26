#![allow(clippy::unwrap_used)]
use super::*;
use crate::store as asks;
use crate::store::{Row, State};
use webagent_host_core::{test_support::store_core, StoreCore};

const NOW: i64 = 1_000_000;

/// The tables with connection `c` of line `line` and its live ask `a`.
async fn tables() -> (tempfile::TempDir, StoreCore) {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    let pool = &store.app_pool;
    asks::schema(pool).await.unwrap();
    asks::schema(pool).await.unwrap();
    sqlx::query(
        "INSERT INTO outside_connections(id,line_id,user_id,agent_id,way,created_at,expires_at,\
         client_key,value) VALUES('c','line','admin','x','a2a',1,2,x'00',x'')",
    )
    .execute(pool)
    .await
    .unwrap();
    ask(pool, "a").await;
    (root, store)
}

fn row(id: &str) -> Row {
    Row {
        id: id.into(),
        chat: None,
        run: None,
        body_digest: "digest".into(),
        state: State::Submitted,
        reason: None,
        created_at: 1,
        state_at: 1,
    }
}

async fn ask(pool: &SqlitePool, id: &str) {
    let made = asks::insert(pool, ("line", "admin"), None, &row(id)).await;
    assert!(made.unwrap());
}

/// Keep configuration `id` of ask `ask`, whose address is at `host`.
async fn keep(pool: &SqlitePool, ask: &str, id: &str, host: &str) -> bool {
    let new = Stored {
        id: id.into(),
        connection: "c".into(),
        url_digest: format!("{host}/hook"),
        host_digest: host.into(),
        sealed: vec![1],
        checked_at: NOW,
    };
    insert(pool, "line", ask, &new, NOW).await.unwrap()
}

async fn tell(pool: &SqlitePool, ask: &str, event: &str) {
    let mut db = pool.acquire().await.unwrap();
    stage(&mut db, ask, event, NOW).await.unwrap();
}

async fn number(pool: &SqlitePool, query: &str) -> i64 {
    sqlx::query_scalar(query).fetch_one(pool).await.unwrap()
}

async fn pending(pool: &SqlitePool) -> i64 {
    let query = "SELECT COUNT(*) FROM outside_delivery WHERE status='pending'";
    number(pool, query).await
}

const ALL: &str = "SELECT COUNT(*) FROM outside_callback";

#[tokio::test]
async fn a_configuration_needs_a_live_ask_of_the_line_an_open_connection_and_room() {
    let (_root, store) = tables().await;
    let pool = &store.app_pool;
    for id in ["1", "2", "3", "4", "5"] {
        assert!(keep(pool, "a", id, "h").await);
    }
    assert!(!keep(pool, "a", "6", "h").await);
    assert!(keep(pool, "a", "5", "other").await, "in place of itself");
    let fifth = of_ask(pool, "a", Some("5")).await.unwrap();
    assert_eq!(fifth[0].host_digest, "other");
    assert!(full(pool, "a", "6").await.unwrap());
    assert!(!full(pool, "a", "5").await.unwrap());

    ask(pool, "b").await;
    let foreign = Stored {
        id: "1".into(),
        ..of_ask(pool, "a", None).await.unwrap().remove(0)
    };
    assert!(!insert(pool, "another", "b", &foreign, NOW).await.unwrap());
    let ending = row("b");
    let ended = asks::set_state(pool, &ending, State::Cancelled, None);
    assert!(ended.await.unwrap());
    assert!(!keep(pool, "b", "1", "h").await);
}

#[tokio::test]
async fn call_backs_go_with_the_connection_that_registered_them() {
    let (_root, store) = tables().await;
    let pool = &store.app_pool;
    assert!(keep(pool, "a", "1", "h").await);
    tell(pool, "a", "working:1").await;
    sqlx::query("UPDATE outside_connections SET last_used_at=5")
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(number(pool, ALL).await, 1);
    sqlx::query("UPDATE outside_connections SET ended_at=5")
        .execute(pool)
        .await
        .unwrap();
    assert_eq!((number(pool, ALL).await, pending(pool).await), (0, 0));
    assert!(!keep(pool, "a", "1", "h").await, "it has ended");
}

#[tokio::test]
async fn a_change_is_noted_once_and_replaces_what_was_not_sent_yet() {
    let (_root, store) = tables().await;
    let pool = &store.app_pool;
    assert!(keep(pool, "a", "1", "h").await);
    tell(pool, "a", "waiting:x").await;
    tell(pool, "a", "waiting:x").await;
    assert_eq!(pending(pool).await, 1);
    assert!(asks::set_state(pool, &row("a"), State::Completed, None)
        .await
        .unwrap());
    // A late look that still saw the ask waiting takes nothing back.
    tell(pool, "a", "waiting:x").await;
    let due = take(pool, NOW + i64::from(u32::MAX))
        .await
        .unwrap()
        .unwrap();
    let event: String = sqlx::query_scalar("SELECT event_key FROM outside_delivery WHERE seq=?")
        .bind(due.seq)
        .fetch_one(pool)
        .await
        .unwrap();
    assert!(event.starts_with("completed:"), "{event}");
    assert!(!superseded(pool, &due).await.unwrap());
    assert_eq!(pending(pool).await, 0);
}

#[tokio::test]
async fn one_address_is_told_in_turn_and_one_host_twice_at_once() {
    let (_root, store) = tables().await;
    let pool = &store.app_pool;
    for id in ["1", "2", "3"] {
        assert!(keep(pool, "a", id, "h").await);
    }
    assert!(keep(pool, "a", "4", "other").await);
    tell(pool, "a", "working:1").await;
    let mut taken = Vec::new();
    while let Some(due) = take(pool, NOW).await.unwrap() {
        taken.push(due);
    }
    let ids: Vec<_> = taken.iter().map(|due| due.callback_id.as_str()).collect();
    assert_eq!(ids, ["1", "2", "4"]);

    // Something newer waits until the message on its way is done.
    tell(pool, "a", "completed:2").await;
    assert_eq!(take(pool, NOW).await.unwrap(), None);
    assert!(superseded(pool, &taken[0]).await.unwrap());
    finish(pool, &taken[0], Outcome::Delivered, NOW)
        .await
        .unwrap();
    let next = take(pool, NOW).await.unwrap().unwrap();
    assert_eq!((next.callback_id.as_str(), next.attempts), ("1", 1));
    assert_ne!(next.webhook_id, taken[0].webhook_id);
}

#[tokio::test]
async fn a_try_counts_unless_it_was_put_off_and_a_cut_off_one_comes_back() {
    let (_root, store) = tables().await;
    let pool = &store.app_pool;
    assert!(keep(pool, "a", "1", "h").await);
    tell(pool, "a", "working:1").await;
    let first = take(pool, NOW).await.unwrap().unwrap();
    let later = Outcome::Later(NOW + 60);
    finish(pool, &first, later, NOW).await.unwrap();
    assert_eq!(take(pool, NOW + 59).await.unwrap(), None);
    let second = take(pool, NOW + 60).await.unwrap().unwrap();
    assert_eq!(second, first, "the same message, still its first try");
    let retry = Outcome::Retry(NOW + 70, "timeout");
    finish(pool, &second, retry, NOW + 60).await.unwrap();
    let third = take(pool, NOW + 70).await.unwrap().unwrap();
    assert_eq!(third.attempts, 2);

    // The app restarted in the middle of it.
    requeue(pool, NOW + 129).await.unwrap();
    assert_eq!(take(pool, NOW + 129).await.unwrap(), None);
    requeue(pool, NOW + 130).await.unwrap();
    let fourth = take(pool, NOW + 130).await.unwrap().unwrap();
    assert_eq!(fourth.webhook_id, first.webhook_id);
    // The outcome of the lost try comes too late to count.
    finish(pool, &third, Outcome::Delivered, NOW).await.unwrap();
    assert!(take(pool, NOW + 500).await.unwrap().is_none());
    sqlx::query("UPDATE outside_delivery SET attempts=6")
        .execute(pool)
        .await
        .unwrap();
    requeue(pool, NOW + 500).await.unwrap();
    assert_eq!(pending(pool).await, 0, "the sixth try was the last");
}

#[tokio::test]
async fn an_address_counts_as_checked_for_a_day_and_for_one_connection() {
    let (_root, store) = tables().await;
    let pool = &store.app_pool;
    assert!(keep(pool, "a", "1", "h").await);
    let look = |connection: &'static str, now: i64| checked(pool, connection, "h/hook", now);
    assert_eq!(look("c", NOW + 5).await.unwrap(), Some(NOW));
    assert_eq!(look("another", NOW + 5).await.unwrap(), None);
    assert_eq!(look("c", NOW + CHECKED).await.unwrap(), None);
    set_checked(pool, "c", "h/hook", NOW + CHECKED)
        .await
        .unwrap();
    let again = look("c", NOW + CHECKED).await.unwrap();
    assert_eq!(again, Some(NOW + CHECKED));
}

#[tokio::test]
async fn only_live_asks_with_a_call_back_are_followed() {
    let (_root, store) = tables().await;
    let pool = &store.app_pool;
    for id in ["b", "c", "d", "without"] {
        ask(pool, id).await;
    }
    for id in ["a", "b", "c", "d"] {
        assert!(keep(pool, id, "1", "h").await);
    }
    for (id, state) in [("b", State::Waiting), ("c", State::Failed)] {
        let moved = asks::set_state(pool, &row(id), state, None).await;
        assert!(moved.unwrap());
    }
    let ids = |found: Vec<(String, String)>| {
        let ids = found.into_iter().map(|(ask, _)| ask);
        ids.collect::<Vec<_>>()
    };
    let all = followed(pool, "", true, 9).await.unwrap();
    assert_eq!(ids(all), ["a", "b", "d"]);
    let working = followed(pool, "", false, 9).await.unwrap();
    assert_eq!(ids(working), ["a", "d"]);
    let rest = followed(pool, "a", true, 1).await.unwrap();
    assert_eq!(ids(rest), ["b"]);
}

#[tokio::test]
async fn what_has_been_over_for_a_month_is_removed() {
    let (_root, store) = tables().await;
    let pool = &store.app_pool;
    ask(pool, "live").await;
    for id in ["a", "live"] {
        assert!(keep(pool, id, "1", "h").await);
    }
    tell(pool, "a", "working:1").await;
    let due = take(pool, NOW).await.unwrap().unwrap();
    finish(pool, &due, Outcome::Delivered, NOW).await.unwrap();
    sqlx::query("UPDATE outside_ask SET state='completed',state_at=? WHERE id='a'")
        .bind(NOW * 1000)
        .execute(pool)
        .await
        .unwrap();
    let left = "SELECT COUNT(*) FROM outside_delivery";
    clean(pool, NOW + KEPT).await.unwrap();
    assert_eq!((number(pool, ALL).await, number(pool, left).await), (2, 1));
    clean(pool, NOW + KEPT + 1).await.unwrap();
    assert_eq!((number(pool, ALL).await, number(pool, left).await), (1, 0));
}
