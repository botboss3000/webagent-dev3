#![allow(clippy::unwrap_used)]
use super::*;
use serde_json::json;
use webagent_host_core::{test_support::store_core, StoreCore};

/// An answer as the callers take it: read, then kept.
async fn answer_in(
    pool: &SqlitePool,
    line: &str,
    id: &str,
    responses: &Value,
) -> Result<Option<Answered>> {
    let Some((answered, _)) = read_in(pool, line, id, responses).await? else {
        return Ok(None);
    };
    keep_in(pool, line, id, &answered).await?;
    Ok(Some(answered))
}

#[tokio::test]
async fn a_form_is_asked_until_it_is_answered_or_a_link_took_its_place() {
    let (_root, store) = tables().await;
    let pool = &store.app_pool;
    let may = |asked| may_ask_in(pool, "line", "r", (asked, "form"));
    assert!(may("person-1").await.unwrap());
    show_in(pool, "line", "r", ("person-1", "form"))
        .await
        .unwrap();
    assert!(may("person-1").await.unwrap());
    let filled = json!({"open-1":{"action":"accept","content":{"q01":"Ada"}}});
    let (answered, content) = read_in(pool, "line", "r", &filled).await.unwrap().unwrap();
    assert_eq!(
        (answered.link.as_str(), content),
        ("form", json!({"q01":"Ada"}))
    );
    assert!(may("person-1").await.unwrap(), "reading keeps nothing");
    keep_in(pool, "line", "r", &answered).await.unwrap();
    assert!(!may("person-1").await.unwrap());
    // The next thing the same work asks for is a new question.
    assert!(may("person-2").await.unwrap());
    show_in(pool, "line", "r", ("person-2", "a link"))
        .await
        .unwrap();
    assert!(!may("person-2").await.unwrap());
}

#[tokio::test]
async fn an_unanswered_form_is_shown_once_more_and_a_late_answer_counts() {
    let (_root, store) = tables().await;
    let pool = &store.app_pool;
    let show = |since| show_form_in(pool, "line", "r", ("person-1", "form"), since);
    let shown = |number, fresh| Shown {
        number,
        fresh,
        answered: false,
    };
    let later = Some(millis() + 1000);
    assert_eq!(show(later).await.unwrap(), shown(1, true));
    // Sent again at once, or only looked at as a task: still the first showing.
    assert_eq!(show(Some(0)).await.unwrap(), shown(1, false));
    assert_eq!(show(None).await.unwrap(), shown(1, false));
    assert_eq!(show(later).await.unwrap(), shown(2, true));
    for since in [later, None] {
        assert_eq!(show(since).await.unwrap(), shown(2, false));
    }
    let may = || may_ask_in(pool, "line", "r", ("person-1", "form"));
    assert!(may().await.unwrap());
    for name in ["open-1", "open-2"] {
        let filled = json!({name:{"action":"accept"}});
        let (answered, _) = read_in(pool, "line", "r", &filled).await.unwrap().unwrap();
        assert_eq!((answered.number, answered.link.as_str()), (2, "form"));
    }
    let cancel = json!({"open-2":{"action":"cancel"}});
    answer_in(pool, "line", "r", &cancel).await.unwrap();
    assert!(!may().await.unwrap());
}

#[tokio::test]
async fn an_answered_form_is_not_shown_again() {
    let (_root, store) = tables().await;
    let pool = &store.app_pool;
    let show = || {
        let later = Some(millis() + 1000);
        show_form_in(pool, "line", "r", ("person-1", "form"), later)
    };
    show().await.unwrap();
    let cancel = json!({"open-1":{"action":"cancel"}});
    answer_in(pool, "line", "r", &cancel).await.unwrap();
    let again = show().await.unwrap();
    assert_eq!(
        (again.number, again.fresh, again.answered),
        (1, false, true)
    );
}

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
            number: 1,
            asked: "person-1".into(),
            link: "a".into(),
            action: Action::Cancel,
            refused: None,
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
async fn the_last_answer_is_known_for_what_was_asked() {
    let (_root, store) = tables().await;
    let pool = &store.app_pool;
    let last = |line, asked| last_in(pool, line, "r", asked);
    assert_eq!(last("line", "person-1").await.unwrap(), None);
    show_in(pool, "line", "r", ("person-1", "a")).await.unwrap();
    assert_eq!(last("line", "person-1").await.unwrap(), Some(None));
    let decline = json!({"open-1":{"action":"decline"}});
    answer_in(pool, "line", "r", &decline).await.unwrap();
    let declined = Some(Some(Action::Decline));
    assert_eq!(last("line", "person-1").await.unwrap(), declined);
    assert_eq!(last("other", "person-1").await.unwrap(), None);
    assert_eq!(last("line", "person-2").await.unwrap(), None);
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
