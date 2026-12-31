// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use webagent_access::Principal;
use webagent_accounts::AccountStatus;
use webagent_app_messages::fixtures::fixture;

fn someone(user: &str, role: Role, kind: CredentialKind, test_account: bool) -> Identity {
    Identity {
        principal: Principal {
            user_id: user.into(),
            status: AccountStatus::Active,
            role,
            tier_id: "free".into(),
            access_revision: 1,
            test_account,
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

pub(crate) fn user(id: &str) -> Identity {
    someone(id, Role::User, CredentialKind::Person, false)
}

pub(crate) fn admin() -> Identity {
    someone("admin", Role::Administrator, CredentialKind::Person, false)
}

pub(crate) fn status(result: Api) -> Result<Value, StatusCode> {
    result
        .map(|Json(value)| value)
        .map_err(|ApiError(status, _)| status)
}

fn hello(reference: &str) -> NewConversation {
    NewConversation {
        subject: "Help".into(),
        text: "Hi".into(),
        reference: reference.into(),
    }
}

#[tokio::test]
async fn only_a_persons_own_account_writes_and_only_administrators_see_everybody() {
    let f = fixture().await;
    let settings = Settings::default();
    assert_eq!(
        status(mine_in(&f.store, None, &settings).await),
        Err(StatusCode::UNAUTHORIZED)
    );
    for who in [
        someone(&f.ann, Role::Guest, CredentialKind::Person, false),
        someone(&f.ann, Role::User, CredentialKind::Person, true),
        someone(&f.ann, Role::User, CredentialKind::Widget, false),
        someone(
            "admin",
            Role::Administrator,
            CredentialKind::AgentBrowser,
            false,
        ),
        someone(
            "admin",
            Role::Administrator,
            CredentialKind::OutsideAgent,
            false,
        ),
    ] {
        let who = Some(&who);
        for refused in [
            mine_in(&f.store, who, &settings).await,
            contact_in(&f.store, who, &settings, &hello("r1")).await,
            listed_in(&f.store, who, "waiting_for_us").await,
        ] {
            assert_eq!(status(refused), Err(StatusCode::FORBIDDEN));
        }
    }
    let ann = user(&f.ann);
    for refused in [
        listed_in(&f.store, Some(&ann), "waiting_for_us").await,
        one_in(&f.store, Some(&ann), "any").await,
    ] {
        assert_eq!(status(refused), Err(StatusCode::FORBIDDEN));
    }
}

#[tokio::test]
async fn a_user_hears_from_the_team_and_the_team_sees_names() {
    let f = fixture().await;
    let settings = Settings::default();
    let (ann, bob, admin) = (user(&f.ann), user(&f.bob), admin());
    let write = |to: &str| TeamConversation {
        user_id: to.into(),
        subject: "Your plan".into(),
        text: "Which one?".into(),
        answer_needed: true,
        reference: "r1".into(),
    };
    assert_eq!(
        status(write_to_in(&f.store, Some(&admin), &write("nobody")).await),
        Err(StatusCode::BAD_REQUEST)
    );
    let sent = status(write_to_in(&f.store, Some(&admin), &write(&f.ann)).await).unwrap();
    let id = sent["conversation"].as_str().unwrap();

    let seen = status(mine_one_in(&f.store, Some(&ann), id).await).unwrap();
    assert_eq!(seen["messages"][0]["from"], "team");
    assert!(!seen.to_string().contains("admin"), "{seen}");
    // Somebody else's id answers like one that does not exist.
    let answer = Answer {
        text: "Pro".into(),
        reference: "r1".into(),
    };
    for refused in [
        mine_one_in(&f.store, Some(&bob), id).await,
        mine_one_in(&f.store, Some(&bob), "missing").await,
        answer_in(&f.store, Some(&bob), &settings, id, &answer).await,
    ] {
        assert_eq!(status(refused), Err(StatusCode::NOT_FOUND));
    }
    // The same reference from another writer is another message.
    status(answer_in(&f.store, Some(&ann), &settings, id, &answer).await).unwrap();

    let list = status(listed_in(&f.store, Some(&admin), "waiting_for_us").await).unwrap();
    assert_eq!(list["counts"]["waiting_for_us"], 1);
    assert_eq!(list["conversations"][0]["user"]["username"], "ann");
    let whole = status(one_in(&f.store, Some(&admin), id).await).unwrap();
    assert_eq!(whole["messages"][1]["author"]["username"], "ann");
    assert_eq!(
        status(listed_in(&f.store, Some(&admin), "lost").await),
        Err(StatusCode::BAD_REQUEST)
    );
}

#[tokio::test]
async fn contact_us_can_be_turned_off() {
    let f = fixture().await;
    let ann = user(&f.ann);
    let mut off = Settings::default();
    off.user_conversations_per_day = 0;
    let page = status(mine_in(&f.store, Some(&ann), &off).await).unwrap();
    assert_eq!(page["may_start"], false);
    assert_eq!(
        status(contact_in(&f.store, Some(&ann), &off, &hello("r1")).await),
        Err(StatusCode::TOO_MANY_REQUESTS)
    );
    assert_eq!(
        status(contact_in(&f.store, Some(&ann), &Settings::default(), &hello("")).await),
        Err(StatusCode::BAD_REQUEST)
    );
}
