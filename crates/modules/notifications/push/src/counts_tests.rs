// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use crate::staff_requests::tests::{fixture::team, someone};
use axum::http::StatusCode;
use webagent_access::identity::CredentialKind;
use webagent_access::Role;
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
    let read = team.store.unread_notice_ids().await.unwrap()[1];
    team.store.mark_notices_read(Some(read)).await.unwrap();
    let unread = team.store.unread_notice_ids().await.unwrap();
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
            json!({"notices": unread, "help": help, "alerts": alerts}),
            "{user}"
        );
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
