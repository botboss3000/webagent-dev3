#![allow(clippy::unwrap_used)]
use super::*;
use serde_json::json;
use webagent_host_core::{test_support::store_core, StoreCore};

async fn tables() -> (tempfile::TempDir, StoreCore) {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    for _ in 0..2 {
        crate::schema(&store.app_pool).await.unwrap();
    }
    (root, store)
}

#[tokio::test]
async fn a_link_is_a_question_once_and_a_new_link_is_a_new_one() {
    let (_root, store) = tables().await;
    let pool = &store.app_pool;
    let show = |link| show_in(pool, "line", "r", ("person-1", link));
    let shown = |number, fresh, answered| Shown {
        number,
        fresh,
        answered,
    };
    assert_eq!(show("a").await.unwrap(), shown(1, true, false));
    assert_eq!(show("a").await.unwrap(), shown(1, false, false));
    let cancel = json!({"open-1":{"action":"cancel"}});
    let answered = answer_in(pool, "line", "r", &cancel).await.unwrap();
    assert_eq!(
        answered,
        Some(Answered {
            asked: "person-1".into(),
            action: Action::Cancel
        })
    );
    assert_eq!(show("a").await.unwrap(), shown(1, false, true));
    assert_eq!(show("b").await.unwrap(), shown(2, true, false));
    // The answer to the earlier link says nothing about this one.
    assert_eq!(answer_in(pool, "line", "r", &cancel).await.unwrap(), None);
    assert_eq!(show("b").await.unwrap(), shown(2, false, false));
}

#[tokio::test]
async fn only_a_known_answer_of_the_same_line_counts_and_the_first_one_stands() {
    let (_root, store) = tables().await;
    let pool = &store.app_pool;
    let kept = || async {
        sqlx::query_scalar::<_, Option<String>>("SELECT answered FROM outside_task")
            .fetch_one(pool)
            .await
            .unwrap()
    };
    let accept = json!({"open-1":{"action":"accept"}});
    assert_eq!(answer_in(pool, "line", "r", &accept).await.unwrap(), None);
    show_in(pool, "line", "r", ("person-1", "a")).await.unwrap();
    for wrong in [
        json!({}),
        json!(null),
        json!({"open-1":"accept"}),
        json!({"open-1":{"action":"approve"}}),
        json!({"open-2":{"action":"accept"}}),
    ] {
        assert_eq!(answer_in(pool, "line", "r", &wrong).await.unwrap(), None);
    }
    assert_eq!(answer_in(pool, "other", "r", &accept).await.unwrap(), None);
    assert_eq!(kept().await, None);
    answer_in(pool, "line", "r", &accept).await.unwrap();
    let decline = json!({"open-1":{"action":"decline"}});
    answer_in(pool, "line", "r", &decline).await.unwrap();
    assert_eq!(kept().await.as_deref(), Some("accept"));
}

#[tokio::test]
async fn old_rows_go() {
    let (_root, store) = tables().await;
    let pool = &store.app_pool;
    show_in(pool, "line", "old", ("p", "a")).await.unwrap();
    sqlx::query("UPDATE outside_task SET updated_at=?")
        .bind(millis() - KEPT - 1)
        .execute(pool)
        .await
        .unwrap();
    show_in(pool, "line", "new", ("p", "b")).await.unwrap();
    let left: Vec<String> = sqlx::query_scalar("SELECT request_id FROM outside_task")
        .fetch_all(pool)
        .await
        .unwrap();
    assert_eq!(left, ["new"]);
}
