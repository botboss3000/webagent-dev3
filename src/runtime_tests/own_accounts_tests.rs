//! "Give this agent its own accounts" through the real routes (docs/account-databases.md, "Groups
//! for clients"): who may, what is read first, and what is refused.
use super::*;
use crate::plus_tier_moved_tests::{call, sign_in_as};
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore, AccountsInit};
use webagent_accounts::group_making::id_for;
use webagent_accounts_host::place;
use webagent_accounts_host::AccountsStore;

pub(super) fn switch(app: &App, on: bool) {
    let mut policy = app.store.read_access_policy().unwrap();
    policy["client_accounts"]["enabled"] = json!(on);
    app.store.write_access_policy(&policy).unwrap();
}
/// An active person of the app.
pub(super) async fn person(app: &App, name: &str) -> String {
    let made = app
        .store
        .create_user_account(name, "fixture-long-password-hash")
        .await
        .unwrap();
    let id = made["user_id"].as_str().unwrap().to_owned();
    app.store
        .update_account_access(&id, 1, access::AccountStatus::Active, "free")
        .await
        .unwrap();
    id
}
/// Somebody who once opened the agent by themselves, as the app writes it down.
pub(super) async fn joined(app: &App, agent: &str, user: &str, origin: &str) {
    let view = app.store.for_agent(agent).await.unwrap();
    let row = json!({"user_id":user,"agent_id":agent,"relationship":"member","revision":1,
        "agent_administrator":false,"origin":origin});
    sqlx::query("INSERT INTO agent_memberships(user_id,agent_id,value) VALUES(?,?,?)")
        .bind(user)
        .bind(agent)
        .bind(view.seal_agent(&row).unwrap())
        .execute(&view.agent_pool)
        .await
        .unwrap();
}
pub(super) fn path(agent: &str) -> String {
    format!("/api/v3/models/agents/{agent}/accounts")
}
/// What the card shows, as `token` may read it.
pub(super) async fn look(app: &App, agent: &str, token: &str) -> Value {
    let (status, body) = call(app, "GET", &path(agent), token, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}
/// The change the card's button sends, with the revision it was shown.
pub(super) async fn give(
    app: &App,
    agent: &str,
    token: &str,
    accounts: &str,
) -> (StatusCode, Value) {
    let revision = look(app, agent, token).await["revision"].clone();
    let body = json!({"expected_revision":revision,"accounts":accounts});
    call(app, "PUT", &path(agent), token, body).await
}
async fn used(app: &App, agent: &str) -> String {
    let group = app.store.accounts_id_of_agent(agent).await.unwrap();
    group.unwrap().as_str().to_owned()
}
async fn admitted(app: &App, user: &str, agent: &str) -> bool {
    app.store.live_access(user, agent).await.unwrap().admitted()
}
/// Somebody in the index of `group`; `pending` as in the middle of a sign-up.
async fn listed(app: &App, group: &str, pending: bool) {
    sqlx::query("INSERT INTO account_index(user_id,accounts_id,pending) VALUES(?,?,?)")
        .bind(uuid())
        .bind(group)
        .bind(pending)
        .execute(&app.store.app_pool)
        .await
        .unwrap();
}

/// An agent of `olga`, an ordinary person, with an Operator, somebody who joined and a guest.
struct Agent {
    _root: TempDir,
    app: App,
    id: String,
    olga: String,
    owner: String,
    otto: String,
    paul: String,
    guest: String,
}
impl Agent {
    async fn new() -> Self {
        let (root, app) = fixture().await;
        app.store.set_registration_policy("open").unwrap();
        let olga = person(&app, "olga").await;
        let owner = sign_in_as(&app, &olga).await;
        let body = json!({"client_request_id":"first-agent","name":"First agent"});
        let (status, made) = call(&app, "POST", "/api/v3/models/agents", &owner, body).await;
        assert_eq!(status, StatusCode::OK, "{made}");
        let id = made["id"].as_str().unwrap().to_owned();
        set_member_access(&app, &id, json!({"visitor_access":true,"share_link":true})).await;
        let otto = person(&app, "otto").await;
        app.store
            .assign_agent_membership(&olga, &otto, &id, access::Relationship::Member, true, 0)
            .await
            .unwrap();
        let paul = person(&app, "paul").await;
        joined(&app, &id, &paul, "app_login").await;
        let guest = app.store.create_guest_account().await.unwrap();
        let guest = guest["user_id"].as_str().unwrap().to_owned();
        joined(&app, &id, &guest, "visitor").await;
        Self {
            _root: root,
            app,
            id,
            olga,
            owner,
            otto,
            paul,
            guest,
        }
    }
}

#[tokio::test]
async fn an_owner_gives_an_agent_its_own_accounts_and_takes_them_back_while_it_is_empty() {
    let a = Agent::new().await;
    let (app, id) = (&a.app, a.id.as_str());
    let admin = sign_in_as(app, "admin").await;
    // Off: the card has nothing to offer, and the route refuses too.
    let shown = look(app, id, &a.owner).await;
    assert_eq!(shown["can_change"], false);
    assert!(shown["who"].is_null(), "nobody is counted for nothing");
    assert_eq!(
        give(app, id, &a.owner, "own").await.0,
        StatusCode::FORBIDDEN
    );
    switch(app, true);

    // The owner and an administrator, nobody else.
    for user in [&a.otto, &a.paul, &a.guest] {
        let token = sign_in_as(app, user).await;
        let (status, _) = call(app, "GET", &path(id), &token, Value::Null).await;
        assert!(matches!(status.as_u16(), 401 | 403), "{status}");
        let body = json!({"expected_revision":1,"accounts":"own"});
        let (status, _) = call(app, "PUT", &path(id), &token, body).await;
        assert!(matches!(status.as_u16(), 401 | 403), "{status}");
    }
    let shown = look(app, id, &a.owner).await;
    assert_eq!(look(app, id, &admin).await, shown);
    assert_eq!(
        (&shown["accounts"], &shown["can_change"]),
        (&json!("app"), &json!(true))
    );
    let who = &shown["who"];
    assert_eq!(
        (&who["people"], &who["guests"], &who["unreadable"]),
        (&json!(1), &json!(1), &json!(0))
    );
    let mut stay: Vec<&str> = who["stay"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| one["username"].as_str().unwrap())
        .collect();
    stay.sort_unstable();
    assert_eq!(stay, ["olga", "otto"]);

    // An agent changed since is read again first.
    let revision = shown["revision"].as_u64().unwrap();
    for (expected, accounts, answer) in [
        (revision - 1, "own", StatusCode::CONFLICT),
        (revision, "app_accounts", StatusCode::CONFLICT),
        (revision, "acc_1", StatusCode::BAD_REQUEST),
        (
            revision,
            "acc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            StatusCode::NOT_FOUND,
        ),
    ] {
        let body = json!({"expected_revision":expected,"accounts":accounts});
        let (status, body) = call(app, "PUT", &path(id), &a.owner, body).await;
        assert_eq!(status, answer, "{accounts} {body}");
    }
    assert_eq!(used(app, id).await, "app_accounts");

    let view = app.store.for_agent(id).await.unwrap();
    let epoch = || async {
        sqlx::query_scalar::<_, i64>("SELECT epoch FROM agent_epoch")
            .fetch_one(&view.agent_pool)
            .await
            .unwrap()
    };
    let before = epoch().await;
    let (status, changed) = give(app, id, &a.owner, "own").await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["revision"], revision + 1);
    assert!(changed["follow_up_error"].is_null(), "{changed}");
    assert!(epoch().await > before, "remembered decisions count no more");
    let own = id_for(&a.olga, id).unwrap();
    assert_eq!(used(app, id).await, own.as_str());
    for (user, stays) in [
        ("admin", true),
        (a.olga.as_str(), true),
        (a.otto.as_str(), true),
        (a.paul.as_str(), false),
        (a.guest.as_str(), false),
    ] {
        assert_eq!(admitted(app, user, id).await, stays, "{user}");
    }

    // Empty: back, with everybody as before, and again to the very same group.
    let shown = look(app, id, &a.owner).await;
    assert_eq!(
        (&shown["accounts"], &shown["can_change"]),
        (&json!("own"), &json!(true))
    );
    assert_eq!(give(app, id, &a.owner, "own").await.0, StatusCode::CONFLICT);
    assert_eq!(
        give(app, id, &a.owner, "app_accounts").await.0,
        StatusCode::OK
    );
    assert!(admitted(app, &a.paul, id).await);
    assert_eq!(give(app, id, &a.owner, "own").await.0, StatusCode::OK);
    assert_eq!(used(app, id).await, own.as_str());
    let groups: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM account_groups")
        .fetch_one(&app.store.app_pool)
        .await
        .unwrap();
    assert_eq!(groups, 1);

    // Switched off, an agent keeps what it has, and an empty one may still go back.
    switch(app, false);
    assert_eq!(look(app, id, &a.owner).await["can_change"], true);
    // From the first sign-up on, also an unfinished one, it stays.
    listed(app, own.as_str(), true).await;
    assert_eq!(look(app, id, &a.owner).await["can_change"], false);
    let (status, refused) = give(app, id, &a.owner, "app_accounts").await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(used(app, id).await, own.as_str());
}

#[tokio::test]
async fn only_a_finished_readable_group_of_the_same_owner_can_be_chosen() {
    let a = Agent::new().await;
    let (app, id) = (&a.app, a.id.as_str());
    switch(app, true);
    let store = &app.store;
    let make = |owner: String| async move {
        place::make_group(&store.root, &store.app_pool, &store.codec, &owner)
            .await
            .unwrap()
    };
    let (foreign, second, third) = (
        make("admin".into()).await,
        make(a.olga.clone()).await,
        make(a.olga.clone()).await,
    );
    let (status, _) = give(app, id, &a.owner, foreign.as_str()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for state in ["making", "deleting"] {
        sqlx::query("UPDATE account_groups SET state=? WHERE accounts_id=?")
            .bind(state)
            .bind(second.as_str())
            .execute(&store.app_pool)
            .await
            .unwrap();
        let (status, body) = give(app, id, &a.owner, second.as_str()).await;
        assert!(!status.is_success(), "{state} {body}");
    }
    let folder = store.root.join("user_accounts").join(third.as_str());
    let aside = store.root.join("aside");
    std::fs::rename(&folder, &aside).unwrap();
    let (status, body) = give(app, id, &a.owner, third.as_str()).await;
    assert!(status.is_server_error(), "{status} {body}");
    assert_eq!(used(app, id).await, "app_accounts");
    std::fs::rename(&aside, &folder).unwrap();
    let (status, body) = give(app, id, &a.owner, third.as_str()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(used(app, id).await, third.as_str());
    // Somebody is in it: not to another group either.
    listed(app, third.as_str(), false).await;
    let (status, _) = give(app, id, &a.owner, "own").await;
    assert_eq!(status, StatusCode::CONFLICT);

    // The app's own agents keep the app's accounts.
    let admin = sign_in_as(app, "admin").await;
    let body = json!({"expected_revision":1,"accounts":"own"});
    let (status, _) = call(app, "PUT", &path("shared_default"), &admin, body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

/// Two presses at once: one change, one group.
#[tokio::test]
async fn two_requests_at_once_change_the_agent_once() {
    let a = Agent::new().await;
    let (app, id) = (&a.app, a.id.as_str());
    switch(app, true);
    let revision = look(app, id, &a.owner).await["revision"].clone();
    let address = path(id);
    let press = || {
        let body = json!({"expected_revision":revision,"accounts":"own"});
        call(app, "PUT", &address, &a.owner, body)
    };
    let (one, other) = tokio::join!(press(), press());
    let mut answers = [one.0, other.0];
    answers.sort_unstable();
    assert_eq!(
        answers,
        [StatusCode::OK, StatusCode::CONFLICT],
        "{} {}",
        one.1,
        other.1
    );
    let after = look(app, id, &a.owner).await;
    assert_eq!(
        after["revision"].as_u64().unwrap(),
        revision.as_u64().unwrap() + 1
    );
}

/// An account that cannot be read is counted as that, never left out.
#[tokio::test]
async fn an_unreadable_member_is_named_as_unreadable() {
    let a = Agent::new().await;
    switch(&a.app, true);
    super::unreadable_account_tests::damage(&a.app.store, &a.paul).await;
    let who = look(&a.app, &a.id, &a.owner).await["who"].clone();
    assert_eq!((&who["people"], &who["unreadable"]), (&json!(0), &json!(1)));
}

/// The group belongs to the agent's owner, also when an administrator gives it.
#[tokio::test]
async fn an_administrator_gives_the_owner_the_group() {
    let a = Agent::new().await;
    switch(&a.app, true);
    let admin = sign_in_as(&a.app, "admin").await;
    let (status, body) = give(&a.app, &a.id, &admin, "own").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let owner: String = sqlx::query_scalar("SELECT owner_id FROM account_groups")
        .fetch_one(&a.app.store.app_pool)
        .await
        .unwrap();
    assert_eq!(owner, a.olga);
}

/// What changed while the request waited for the gate counts.
#[tokio::test]
async fn the_setting_and_the_owner_are_asked_again_under_the_gate() {
    for suspended in [false, true] {
        let a = Agent::new().await;
        let (app, id) = (&a.app, a.id.as_str());
        switch(app, true);
        let revision = look(app, id, &a.owner).await["revision"].clone();
        let guard = app.gate.lock().await;
        let asked = app.gate.exclusive_count();
        let press = {
            let (app, address, owner) = (app.clone(), path(id), a.owner.clone());
            let body = json!({"expected_revision":revision,"accounts":"own"});
            tokio::spawn(async move { call(&app, "PUT", &address, &owner, body).await })
        };
        let waiting = async {
            while app.gate.exclusive_count() == asked {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(60), waiting)
            .await
            .unwrap();
        if suspended {
            let account = app.store.account_by_id(&a.olga).await.unwrap().unwrap();
            let revision = account["access_revision"].as_u64().unwrap();
            app.store
                .update_account_access(&a.olga, revision, access::AccountStatus::Suspended, "free")
                .await
                .unwrap();
        } else {
            switch(app, false);
        }
        drop(guard);
        let (status, body) = press.await.unwrap();
        assert!(!status.is_success(), "{status} {body}");
        assert_eq!(used(app, id).await, "app_accounts");
    }
}

#[tokio::test]
async fn an_owner_gets_no_more_groups_by_deleting_and_making_agents() {
    let a = Agent::new().await;
    let app = &a.app;
    let mut policy = app.store.read_access_policy().unwrap();
    policy["client_accounts"] = json!({"enabled":true,"groups_per_owner":1});
    app.store.write_access_policy(&policy).unwrap();
    let (status, body) = give(app, &a.id, &a.owner, "own").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // The agent goes, its group and its place stay.
    let agent = format!("/api/v3/models/agents/{}", a.id);
    for (method, path) in [("POST", format!("{agent}/remove")), ("DELETE", agent)] {
        let revision = look(app, &a.id, &a.owner).await["revision"].clone();
        let gone = json!({"expected_revision":revision});
        let (status, body) = call(app, method, &path, &a.owner, gone).await;
        assert!(status.is_success(), "{method} {status} {body}");
    }
    let body = json!({"client_request_id":"second-agent","name":"Second agent"});
    let (_, made) = call(app, "POST", "/api/v3/models/agents", &a.owner, body).await;
    let second = made["id"].as_str().unwrap();
    let (status, body) = give(app, second, &a.owner, "own").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body.to_string().contains("as one owner can have"), "{body}");
    assert_eq!(used(app, second).await, "app_accounts");
    let id = id_for(&a.olga, second).unwrap();
    assert!(!app
        .store
        .root
        .join("user_accounts")
        .join(id.as_str())
        .exists());
}
