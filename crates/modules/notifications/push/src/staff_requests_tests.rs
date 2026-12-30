// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use webagent_access::{Principal, Role};
use webagent_accounts::AccountStatus;
use webagent_chat_host_storage::help_alerts::{recipients, stage};
use webagent_chat_host_storage::SharedChatStore;

#[path = "../../../chat/host-storage/src/help_alerts_fixture_tests.rs"]
pub(crate) mod fixture;
use fixture::{team, Team, AGENT, CHAT, REASON};

pub(crate) fn someone(user: &str, role: Role, kind: CredentialKind) -> Identity {
    Identity {
        principal: Principal {
            user_id: user.into(),
            status: AccountStatus::Active,
            role,
            tier_id: "free".into(),
            access_revision: 1,
            test_account: false,
        },
        username: user.into(),
        generation: "g1".into(),
        auth_epoch: Some(1),
        kind,
        credential_key: format!("auth:{user}"),
        credential_record: Vec::new(),
        agent_id: None,
    }
}

async fn listed(team: &Team, user: &str, role: Role) -> Value {
    let who = someone(user, role, CredentialKind::Person);
    let Ok(Json(value)) = list_in(&team.store, Some(&who)).await else {
        panic!("{user} was refused");
    };
    value
}

#[tokio::test]
async fn staff_see_who_waits_and_nothing_of_the_chat() {
    let team = team().await;
    let asked = now();
    team.ask("h1", asked).await;
    let row = json!({"session_id":CHAT,"agent":{"id":AGENT,"name":"Helper"},"person":"Ana",
        "requested_at":asked,"reason":REASON});
    for user in ["olga", "oscar"] {
        assert_eq!(
            listed(&team, user, Role::User).await,
            json!({"requests":[row],"count":1}),
            "{user}"
        );
    }
    let none = json!({"requests":[],"count":0});
    assert_eq!(listed(&team, "admin", Role::Administrator).await, none);
    assert_eq!(listed(&team, "ana", Role::User).await, none);
    assert_eq!(listed(&team, "visitor", Role::Guest).await, none);

    // Both are read now: whether they are staff, and whether the request still waits.
    team.member("oscar", "member", false).await;
    assert_eq!(listed(&team, "oscar", Role::User).await, none);
    team.help("h1", "taken", asked).await;
    assert_eq!(listed(&team, "olga", Role::User).await, none);
}

#[tokio::test]
async fn only_a_persons_own_sign_in_lists_requests() {
    let team = team().await;
    let status = |result: Api| result.map(|_| ()).map_err(|ApiError(status, _)| status);
    assert_eq!(
        status(list_in(&team.store, None).await),
        Err(StatusCode::UNAUTHORIZED)
    );
    for kind in [
        CredentialKind::AgentBrowser,
        CredentialKind::Widget,
        CredentialKind::OutsideAgent,
    ] {
        let who = someone("olga", Role::User, kind);
        assert_eq!(
            status(list_in(&team.store, Some(&who)).await),
            Err(StatusCode::FORBIDDEN)
        );
    }
}
