// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use crate::staff_requests::tests::{fixture::team, someone};
use axum::http::StatusCode;
use webagent_access::identity::CredentialKind;
use webagent_access::Role;
use webagent_app_messages::{open, post, Opening, Post, Settings, Side};
use webagent_host_core::{now, ApiError};
use webagent_notifications::alerts::{record, Raised};

#[tokio::test]
async fn counts_say_what_waits_and_only_administrators_hear_of_alerts() {
    let team = team().await;
    for message in ["one", "two"] {
        team.store
            .add_notice("storage", "info", message)
            .await
            .unwrap();
    }
    let read = team.store.unread_notices().await.unwrap()[1].0;
    team.store.mark_notices_read(Some(read)).await.unwrap();
    let unread: Vec<i64> = team
        .store
        .unread_notices()
        .await
        .unwrap()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(unread.len(), 1);
    team.ask("h1", now()).await;
    let raised = Raised {
        kind: "login_blocked".into(),
        severity: "warning".into(),
        count: 1,
        window_seconds: 60,
        detail: None,
    };
    webagent_notifications::alerts::schema(&team.store.app_pool)
        .await
        .unwrap();
    record(&team.store.app_pool, &raised, 1).await.unwrap();
    let opening = Opening {
        user: "olga",
        source_type: "contact",
        source_id: "",
        subject: "Invoice",
    };
    let asked = Post {
        side: Side::User,
        author: Some("olga"),
        text: "Where is it?",
        answer_needed: false,
        reference: "r1",
    };
    let limits = Settings::live();
    let opened = open(&team.store, &opening, &asked, &limits, now())
        .await
        .unwrap()
        .unwrap();
    let news = |number| {
        json!({"count": 1, "newest":
            {"conversation": opened.conversation, "number": number, "subject": "Invoice"}})
    };
    let none = json!({"count": 0, "newest": null});

    for (user, role, help, alerts) in [
        ("olga", Role::User, 1, false),
        ("ana", Role::User, 0, false),
        ("admin", Role::Administrator, 0, true),
    ] {
        let who = someone(user, role, CredentialKind::Person);
        let Ok(Json(value)) = counts_in(&team.store, Some(&who)).await else {
            panic!("{user} was refused");
        };
        assert_eq!(
            value,
            json!({"notices": unread, "agents": 0, "help": help, "alerts": alerts, "messages": none,
                "announcements": none,
                "team": if alerts { news(opened.number) } else { Value::Null }}),
            "{user}"
        );
        // The number is the one the Notifications page lists.
        let Ok(Json(page)) = crate::staff_requests::list_in(&team.store, Some(&who)).await else {
            panic!("{user} was refused the list");
        };
        assert_eq!(page["count"], help, "{user}");
    }

    // The answer is news for the one who asked, and waits for nobody else.
    let answer = Post {
        side: Side::Administrators,
        author: Some("admin"),
        reference: "r2",
        ..asked
    };
    let answered = post(&team.store, &opened.conversation, &answer, &limits, now())
        .await
        .unwrap()
        .unwrap();
    for (user, role, messages, waiting) in [
        ("olga", Role::User, news(answered.number), Value::Null),
        ("ana", Role::User, none.clone(), Value::Null),
        ("admin", Role::Administrator, none.clone(), none.clone()),
    ] {
        let who = someone(user, role, CredentialKind::Person);
        let Ok(Json(value)) = counts_in(&team.store, Some(&who)).await else {
            panic!("{user} was refused");
        };
        assert_eq!(value["messages"], messages, "{user}");
        assert_eq!(value["team"], waiting, "{user}");
    }
}

#[tokio::test]
async fn only_a_persons_own_sign_in_reads_the_counts() {
    let team = team().await;
    let status = |result: Api| result.map(|_| ()).map_err(|ApiError(status, _)| status);
    assert_eq!(
        status(counts_in(&team.store, None).await),
        Err(StatusCode::UNAUTHORIZED)
    );
    for kind in [
        CredentialKind::AgentBrowser,
        CredentialKind::Widget,
        CredentialKind::OutsideAgent,
    ] {
        let who = someone("admin", Role::Administrator, kind);
        assert_eq!(
            status(counts_in(&team.store, Some(&who)).await),
            Err(StatusCode::FORBIDDEN)
        );
    }
}
