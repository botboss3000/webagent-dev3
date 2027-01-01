use crate::store::{connection, digest};
use crate::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde_json::{json, Value};
use webagent_access::{AccountStatus, Relationship};
use webagent_access_host_storage::{
    AccessPolicyStore, AccessRepositoryStore, AccountsInit, CapabilityStore,
};
use webagent_accounts_host::AccountsStore;
use webagent_outside_agents::{
    Approved, Basis, ClientFacts, Connection, EndReason, Pause, Standing, Way,
};
use webagent_store_host::{store::StoreExt, Store};

pub(crate) const AGENT: &str = "shared_default";
pub(crate) const RESOURCE: &str = "https://app.example/agent/helper/mcp";
pub(crate) const VERIFIER: &str = "a-secret-only-the-outside-app-knows-0123456789";
const BACK: &str = "https://client.example/back";
const CLIENT: &str = "https://client.example/client.json";
pub(crate) const T0: i64 = 1_800_000_000;
const DAY: i64 = 24 * 60 * 60;

pub(crate) struct Fixture {
    pub(crate) root: tempfile::TempDir,
    pub(crate) store: Store,
    /// An ordinary member of the agent.
    pub(crate) user: String,
}

/// The short name of [`AGENT`] is `name` from now on. The real one of the app's own agent is fixed.
async fn called(store: &Store, name: &str) {
    for set in [
        "UPDATE agent_short_names SET current=0 WHERE agent_id=?",
        "INSERT INTO agent_short_names(agent_id,name,current,created_at,random) VALUES(?,?,1,1,1)",
    ] {
        let mut query = sqlx::query(set).bind(AGENT);
        if set.starts_with("INSERT") {
            query = query.bind(name);
        }
        query.execute(&store.app_pool).await.unwrap();
    }
}

impl Fixture {
    /// The app-wide switch on, and "ask over MCP" open for the Member level.
    pub(crate) async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("admin", "fixture-hash", "generation")
            .await
            .unwrap();
        schema(&store.app_pool).await.unwrap();
        // A second start finds the tables there.
        schema(&store.app_pool).await.unwrap();
        called(&store, "helper").await;
        let user = store
            .create_user_account("person", "a-fixture-hash-of-enough-length")
            .await
            .unwrap()["user_id"]
            .as_str()
            .unwrap()
            .to_owned();
        store
            .update_account_access(&user, 1, AccountStatus::Active, "free")
            .await
            .unwrap();
        store
            .set_agent_membership(&user, AGENT, Relationship::Member, 0)
            .await
            .unwrap();
        let fixture = Self { root, store, user };
        fixture.app_switch(true, 20);
        fixture.member_switch(true).await;
        fixture
    }

    pub(crate) fn app_switch(&self, enabled: bool, connections: u32) {
        let mut policy = self.store.read_access_policy().unwrap();
        policy["outside_agents"] = json!({"enabled":enabled,"connections_per_person":connections});
        self.store.write_access_policy(&policy).unwrap();
    }

    pub(crate) async fn member_switch(&self, on: bool) {
        let levels = self.store.capability_levels(AGENT).await.unwrap();
        let mut level = levels.levels["member"].clone();
        level.outside_access.mcp_agent = on;
        self.store
            .save_capability_level(AGENT, level, levels.revision)
            .await
            .unwrap();
    }

    async fn appoint(&self, operator: bool) {
        let revision = self
            .store
            .agent_membership(&self.user, AGENT)
            .await
            .unwrap()
            .unwrap()["revision"]
            .as_u64()
            .unwrap();
        self.store
            .assign_agent_membership(
                "admin",
                &self.user,
                AGENT,
                Relationship::Member,
                operator,
                revision,
            )
            .await
            .unwrap();
    }

    pub(crate) async fn change_account(&self, change: impl Fn(&mut Value)) {
        let mut account = self.account().await;
        change(&mut account);
        sqlx::query("UPDATE user_accounts SET value=? WHERE user_id=?")
            .bind(self.store.seal_account(&account).unwrap())
            .bind(&self.user)
            .execute(&self.store.accounts_pool)
            .await
            .unwrap();
    }

    async fn account(&self) -> Value {
        self.store.account_by_id(&self.user).await.unwrap().unwrap()
    }

    pub(crate) async fn approved(&self) -> Approved {
        let live = self.store.live_access(&self.user, AGENT).await.unwrap();
        Approved {
            user_id: self.user.clone(),
            agent_id: AGENT.into(),
            way: Way::McpAgent,
            client: ClientFacts {
                client_id: CLIENT.into(),
                name: "Client".into(),
                host: "client.example".into(),
                return_host: "client.example".into(),
                checked: true,
            },
            basis: Basis {
                generation: self.account().await["generation"].as_str().unwrap().into(),
                level: live.capability_level.id,
                administrator: false,
            },
            redirect_uri: BACK.into(),
            code_challenge: URL_SAFE_NO_PAD.encode(digest(VERIFIER)),
            resource: RESOURCE.into(),
            visitor_proof: None,
        }
    }

    async fn collect(&self, code: &str, now: i64) -> Result<Tokens, Refusal> {
        exchange(&self.store, &sent(code), now).await.unwrap()
    }

    async fn connect_as(&self, approved: &Approved, now: i64) -> Result<Tokens, Refusal> {
        let code = issue_code(&self.store, approved, now).await.unwrap();
        self.collect(&code, now).await
    }

    pub(crate) async fn connect(&self, now: i64) -> (Tokens, Connection) {
        let tokens = given(self.connect_as(&self.approved().await, now).await);
        let connection = self.open(&tokens.access, now).await;
        (tokens, connection)
    }

    async fn renew(&self, token: &str, now: i64) -> Result<Tokens, Refusal> {
        let sent = Refresh {
            token,
            client_id: CLIENT,
            resource: Some(RESOURCE),
        };
        refresh(&self.store, &sent, now).await.unwrap()
    }

    async fn check(&self, token: &str, now: i64) -> Option<Standing> {
        check(&self.store, token, RESOURCE, now).await.unwrap()
    }

    async fn open(&self, token: &str, now: i64) -> Connection {
        match self.check(token, now).await {
            Some(Standing::Open(connection)) => *connection,
            other => panic!("not open: {other:?}"),
        }
    }

    pub(crate) async fn ended(&self, id: &str) -> Option<EndReason> {
        let connection = connection(&self.store, id).await.unwrap().unwrap();
        connection.ended.map(|(_, reason)| reason)
    }

    async fn tokens_of(&self, id: &str) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM outside_tokens WHERE connection_id=?")
            .bind(id)
            .fetch_one(&self.store.app_pool)
            .await
            .unwrap()
    }
}

fn sent(code: &str) -> Exchange<'_> {
    Exchange {
        code,
        client_id: CLIENT,
        redirect_uri: BACK,
        verifier: VERIFIER,
        resource: RESOURCE,
    }
}

fn given(result: Result<Tokens, Refusal>) -> Tokens {
    match result {
        Ok(tokens) => tokens,
        Err(refusal) => panic!("refused: {refusal:?}"),
    }
}

fn refused(result: Result<Tokens, Refusal>) -> Refusal {
    result.err().expect("tokens were given")
}

#[tokio::test]
async fn a_code_gives_one_connection_for_one_agent_and_way() {
    let f = Fixture::new().await;
    let approved = f.approved().await;
    let code = issue_code(&f.store, &approved, T0).await.unwrap();
    // Each wrong proof is refused and leaves the code unspent.
    for (wrong, refusal) in [
        (
            Exchange {
                client_id: "other",
                ..sent(&code)
            },
            Refusal::InvalidGrant,
        ),
        (
            Exchange {
                redirect_uri: "https://client.example/x",
                ..sent(&code)
            },
            Refusal::InvalidGrant,
        ),
        (
            Exchange {
                verifier: "",
                ..sent(&code)
            },
            Refusal::InvalidGrant,
        ),
        (
            Exchange {
                verifier: &approved.code_challenge,
                ..sent(&code)
            },
            Refusal::InvalidGrant,
        ),
        (
            Exchange {
                resource: "https://app.example/agent/other/mcp",
                ..sent(&code)
            },
            Refusal::InvalidTarget,
        ),
    ] {
        assert_eq!(
            refused(exchange(&f.store, &wrong, T0).await.unwrap()),
            refusal
        );
    }
    let tokens = given(f.collect(&code, T0 + 1).await);
    assert_eq!(tokens.expires_in, 3600);
    let connection = f.open(&tokens.access, T0 + 2).await;
    assert_eq!(connection.user_id, f.user);
    assert_eq!(connection.expires_at, T0 + 1 + 30 * DAY);
    assert_eq!(connection.client, approved.client);

    // Another address, the wrong kind of token and an old one all look unknown.
    let access = tokens.access.as_str();
    for (token, resource, now) in [
        (access, "https://app.example/agent/other/mcp", T0 + 2),
        (access, "https://app.example/agent/helper/a2a", T0 + 2),
        (access, "https://app.example/mcp", T0 + 2),
        (tokens.refresh.as_str(), RESOURCE, T0 + 2),
        (code.as_str(), RESOURCE, T0 + 2),
        ("waa_unknown", RESOURCE, T0 + 2),
        (access, RESOURCE, T0 + 3601),
    ] {
        assert_eq!(check(&f.store, token, resource, now).await.unwrap(), None);
    }
    // An access token renews nothing, and neither does another app or address.
    assert_eq!(
        refused(f.renew(&tokens.access, T0 + 3).await),
        Refusal::InvalidGrant
    );
    let other_app = Refresh {
        token: &tokens.refresh,
        client_id: "other",
        resource: None,
    };
    assert_eq!(
        refused(refresh(&f.store, &other_app, T0 + 3).await.unwrap()),
        Refusal::InvalidGrant
    );
    let other_way = Refresh {
        token: &tokens.refresh,
        client_id: CLIENT,
        resource: Some("https://app.example/agent/helper/a2a"),
    };
    assert_eq!(
        refused(refresh(&f.store, &other_way, T0 + 3).await.unwrap()),
        Refusal::InvalidTarget
    );
    assert_eq!(f.ended(&connection.id).await, None);

    // No token text is anywhere in the database files.
    sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(&f.store.app_pool)
        .await
        .unwrap();
    let mut folders = vec![f.root.path().to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if let Ok(bytes) = std::fs::read(&path) {
                for token in [&code, &tokens.access, &tokens.refresh] {
                    let found = bytes
                        .windows(token.len())
                        .any(|part| part == token.as_bytes());
                    assert!(!found, "{}", path.display());
                }
            }
        }
    }
}

#[tokio::test]
async fn a_code_used_twice_or_too_late_connects_nobody() {
    let f = Fixture::new().await;
    let late = issue_code(&f.store, &f.approved().await, T0).await.unwrap();
    assert_eq!(
        refused(f.collect(&late, T0 + 60).await),
        Refusal::InvalidGrant
    );

    let code = issue_code(&f.store, &f.approved().await, T0).await.unwrap();
    let first = given(f.collect(&code, T0).await);
    let id = f.open(&first.access, T0).await.id;
    assert_eq!(
        refused(f.collect(&code, T0 + 5).await),
        Refusal::InvalidGrant
    );
    assert_eq!(f.ended(&id).await, Some(EndReason::TokenReuse));
    assert_eq!(f.check(&first.access, T0 + 5).await, None);
    assert_eq!(f.tokens_of(&id).await, 0);

    // At the same moment one wins, and the other use ends that connection.
    let code = issue_code(&f.store, &f.approved().await, T0).await.unwrap();
    let (one, two) = tokio::join!(f.collect(&code, T0), f.collect(&code, T0));
    let winner = match (one, two) {
        (Ok(tokens), Err(Refusal::InvalidGrant)) | (Err(Refusal::InvalidGrant), Ok(tokens)) => {
            tokens
        }
        _ => panic!("one of two uses must win"),
    };
    assert_eq!(f.check(&winner.access, T0).await, None);
}

#[tokio::test]
async fn renewal_keeps_the_end_and_a_lost_answer_is_no_alarm() {
    let f = Fixture::new().await;
    let (first, connection) = f.connect(T0).await;
    let second = given(f.renew(&first.refresh, T0 + 3000).await);
    // The answer was lost: the same token again, also twice at the same moment.
    let (third, fourth) = tokio::join!(
        f.renew(&first.refresh, T0 + 3010),
        f.renew(&first.refresh, T0 + 3010)
    );
    let (third, fourth) = (given(third), given(fourth));
    for tokens in [&second, &third, &fourth] {
        let open = f.open(&tokens.access, T0 + 3011).await;
        assert_eq!((&open.id, open.expires_at), (&connection.id, T0 + 30 * DAY));
    }
    // The app goes on with one pair; the other pairs' access tokens only run out.
    let next = given(f.renew(&third.refresh, T0 + 6000).await);
    f.open(&next.access, T0 + 6001).await;
    f.open(&second.access, T0 + 6001).await;

    // Near the end an access token never outlives the connection.
    let last = given(f.renew(&next.refresh, T0 + 30 * DAY - 100).await);
    assert_eq!(last.expires_in, 100);
    assert_eq!(f.check(&last.access, T0 + 30 * DAY).await, None);
    assert_eq!(
        refused(f.renew(&last.refresh, T0 + 30 * DAY).await),
        Refusal::InvalidGrant
    );
}

#[tokio::test]
async fn two_holders_of_one_connection_end_it() {
    let f = Fixture::new().await;
    // Both chains of a double renewal are used on.
    let (first, connection) = f.connect(T0).await;
    let app = given(f.renew(&first.refresh, T0 + 10).await);
    let thief = given(f.renew(&first.refresh, T0 + 20).await);
    let app = given(f.renew(&app.refresh, T0 + 30).await);
    assert_eq!(
        refused(f.renew(&thief.refresh, T0 + 40).await),
        Refusal::InvalidGrant
    );
    assert_eq!(f.ended(&connection.id).await, Some(EndReason::TokenReuse));
    assert_eq!(f.check(&app.access, T0 + 41).await, None);

    // A token used more than a minute ago.
    let (first, connection) = f.connect(T0).await;
    given(f.renew(&first.refresh, T0 + 10).await);
    assert_eq!(
        refused(f.renew(&first.refresh, T0 + 71).await),
        Refusal::InvalidGrant
    );
    assert_eq!(f.ended(&connection.id).await, Some(EndReason::TokenReuse));

    // A token used a moment ago whose new pair was already renewed.
    let (first, connection) = f.connect(T0).await;
    let second = given(f.renew(&first.refresh, T0 + 10).await);
    given(f.renew(&second.refresh, T0 + 11).await);
    assert_eq!(
        refused(f.renew(&first.refresh, T0 + 12).await),
        Refusal::InvalidGrant
    );
    assert_eq!(f.ended(&connection.id).await, Some(EndReason::TokenReuse));
}

#[tokio::test]
async fn an_ended_connection_stays_ended_and_is_audited_once() {
    let f = Fixture::new().await;
    let (tokens, connection) = f.connect(T0).await;
    // Cancel and renewal at the same moment: no token outlives the cancel.
    let (cancelled, renewed) = tokio::join!(
        end(&f.store, &connection.id, EndReason::Person, T0 + 5),
        f.renew(&tokens.refresh, T0 + 5)
    );
    assert!(cancelled.unwrap());
    if let Ok(renewed) = renewed {
        assert_eq!(f.check(&renewed.access, T0 + 6).await, None);
    }
    assert_eq!(f.check(&tokens.access, T0 + 6).await, None);
    assert_eq!(f.tokens_of(&connection.id).await, 0);
    assert!(!end(&f.store, &connection.id, EndReason::Client, T0 + 7)
        .await
        .unwrap());
    assert!(!end(&f.store, "unknown", EndReason::Person, T0 + 7)
        .await
        .unwrap());
    assert_eq!(
        still_open(&f.store, &connection.id, T0 + 8).await.unwrap(),
        Standing::Ended(EndReason::Person)
    );

    // The app gives a connection up with either token; an unknown token changes nothing.
    for by_access in [true, false] {
        let (tokens, connection) = f.connect(T0).await;
        revoke(&f.store, "war_unknown", T0 + 1).await.unwrap();
        assert_eq!(f.ended(&connection.id).await, None);
        let token = if by_access {
            &tokens.access
        } else {
            &tokens.refresh
        };
        revoke(&f.store, token, T0 + 1).await.unwrap();
        assert_eq!(f.ended(&connection.id).await, Some(EndReason::Client));
    }

    let audit = f.store.access_audit(200).await.unwrap();
    let of = |kind: &str| -> Vec<&Value> {
        audit
            .iter()
            .filter(|entry| {
                entry["kind"] == kind && entry["detail"]["connection_id"] == connection.id.as_str()
            })
            .collect()
    };
    assert_eq!(of("outside_connection_created").len(), 1);
    let ended = of("outside_connection_ended");
    assert_eq!(ended.len(), 1);
    assert_eq!(
        ended[0]["detail"],
        json!({"connection_id":connection.id,"user_id":f.user,"agent_id":AGENT,
            "way":"mcp_agent","reason":"person"})
    );
}

#[tokio::test]
async fn switches_and_access_pause_a_connection_and_give_it_back() {
    let f = Fixture::new().await;
    let (tokens, connection) = f.connect(T0).await;
    let paused = |pause| Some(Standing::Paused(pause));

    f.app_switch(false, 20);
    assert_eq!(f.check(&tokens.access, T0 + 1).await, paused(Pause::AppOff));
    assert_eq!(
        still_open(&f.store, &connection.id, T0 + 1).await.unwrap(),
        Standing::Paused(Pause::AppOff)
    );
    // Not "invalid": the app would throw its connection away.
    assert_eq!(
        refused(f.renew(&tokens.refresh, T0 + 1).await),
        Refusal::Unavailable
    );
    assert_eq!(
        refused(f.connect_as(&f.approved().await, T0 + 1).await),
        Refusal::Unavailable
    );
    f.app_switch(true, 20);
    f.open(&tokens.access, T0 + 2).await;

    f.member_switch(false).await;
    assert_eq!(
        f.check(&tokens.access, T0 + 3).await,
        paused(Pause::LevelOff)
    );
    assert_eq!(
        refused(f.connect_as(&f.approved().await, T0 + 3).await),
        Refusal::InvalidGrant
    );
    // Its tokens stay fresh for later.
    let tokens = given(f.renew(&tokens.refresh, T0 + 4).await);
    f.member_switch(true).await;
    f.open(&tokens.access, T0 + 5).await;

    for status in ["archived", "active"] {
        sqlx::query("UPDATE agents SET status=? WHERE id=?")
            .bind(status)
            .bind(AGENT)
            .execute(&f.store.agent_pool)
            .await
            .unwrap();
        let standing = f.check(&tokens.access, T0 + 6).await;
        if status == "active" {
            assert!(matches!(standing, Some(Standing::Open(_))));
        } else {
            assert_eq!(standing, paused(Pause::NoAccess));
        }
    }
    assert_eq!(f.ended(&connection.id).await, None);
}

#[tokio::test]
async fn more_rights_need_a_new_allow_and_fewer_do_not() {
    let f = Fixture::new().await;
    let (tokens, connection) = f.connect(T0).await;
    let before = f.approved().await;
    f.appoint(true).await;
    assert_eq!(
        f.check(&tokens.access, T0 + 1).await,
        Some(Standing::Ended(EndReason::LevelRaised))
    );
    assert_eq!(f.ended(&connection.id).await, Some(EndReason::LevelRaised));
    // Raised between Allow and the app collecting its tokens.
    assert_eq!(
        refused(f.connect_as(&before, T0 + 1).await),
        Refusal::InvalidGrant
    );

    // Allowed as Operator and lowered again: it goes on with what the lower level has.
    let mut as_operator = before.clone();
    as_operator.basis.level = "operator".into();
    f.appoint(false).await;
    let tokens = given(f.connect_as(&as_operator, T0 + 2).await);
    f.open(&tokens.access, T0 + 3).await;
}

#[tokio::test]
async fn an_account_change_ends_every_connection_of_it() {
    let f = Fixture::new().await;
    for change in [
        (|account: &mut Value| account["generation"] = json!("another password")) as fn(&mut Value),
        |account| account["status"] = json!("disabled"),
        |account| account["is_approved"] = json!(false),
        |account| account["is_test_account"] = json!(true),
    ] {
        let (tokens, connection) = f.connect(T0).await;
        let account = f.account().await;
        f.change_account(change).await;
        // Seen by a renewal as well as by a call.
        assert_eq!(
            refused(f.renew(&tokens.refresh, T0 + 1).await),
            Refusal::InvalidGrant
        );
        assert_eq!(f.check(&tokens.access, T0 + 1).await, None);
        assert_eq!(
            f.ended(&connection.id).await,
            Some(EndReason::AccountChanged)
        );
        f.change_account(|value| *value = account.clone()).await;
    }
}

#[tokio::test]
async fn a_line_goes_on_after_renewal_but_not_after_a_cancel() {
    let f = Fixture::new().await;
    let (_, first) = f.connect(T0).await;
    // A second computer with the same app shares the line.
    let (_, second) = f.connect(T0 + 10 * DAY).await;
    assert_eq!(second.line_id, first.line_id);
    assert_ne!(second.id, first.id);
    let mut other_app = f.approved().await;
    other_app.client.client_id = "https://other.example/client.json".into();
    let code = issue_code(&f.store, &other_app, T0).await.unwrap();
    let from_other = Exchange {
        client_id: &other_app.client.client_id,
        ..sent(&code)
    };
    let other = given(exchange(&f.store, &from_other, T0).await.unwrap());
    assert_ne!(f.open(&other.access, T0).await.line_id, first.line_id);

    let on = |id: String, now| {
        let store = &f.store;
        async move {
            match carried_on(store, &id, now).await.unwrap() {
                Carried::On(connection) => connection.id,
                other => format!("{other:?}"),
            }
        }
    };
    assert_eq!(on(first.id.clone(), T0 + 1).await, first.id);
    // After its 30 days, with and without the minute pass having written it down.
    let after = T0 + 30 * DAY + 1;
    assert_eq!(on(first.id.clone(), after).await, second.id);
    pass(&f.store, after).await.unwrap();
    assert_eq!(f.ended(&first.id).await, Some(EndReason::Expired));
    assert_eq!(on(first.id.clone(), after).await, second.id);
    f.app_switch(false, 20);
    assert_eq!(on(first.id.clone(), after).await, "Paused");
    f.app_switch(true, 20);
    // Nothing goes on from a cancelled connection, or into one. The first only ran out, so its
    // work waits for the person to connect again.
    end(&f.store, &second.id, EndReason::Person, after)
        .await
        .unwrap();
    assert_eq!(on(second.id.clone(), after).await, "Ended");
    assert_eq!(on(first.id.clone(), after).await, "Expired");
    assert_eq!(on("unknown".into(), after).await, "Ended");
    // The person's next connection finds the line again.
    assert_eq!(f.connect(after).await.1.line_id, first.line_id);
}

#[tokio::test]
async fn the_cap_counts_open_connections_and_leaves_the_code_unspent() {
    let f = Fixture::new().await;
    f.app_switch(true, 1);
    let approved = f.approved().await;
    let codes = [
        issue_code(&f.store, &approved, T0).await.unwrap(),
        issue_code(&f.store, &approved, T0).await.unwrap(),
    ];
    let results = tokio::join!(f.collect(&codes[0], T0), f.collect(&codes[1], T0));
    let (tokens, unspent) = match results {
        (Ok(tokens), Err(Refusal::TooMany(1))) => (tokens, &codes[1]),
        (Err(Refusal::TooMany(1)), Ok(tokens)) => (tokens, &codes[0]),
        _ => panic!("exactly one of two may connect"),
    };
    let id = f.open(&tokens.access, T0).await.id;
    end(&f.store, &id, EndReason::Person, T0 + 1).await.unwrap();
    given(f.collect(unspent, T0 + 2).await);
}

#[tokio::test]
async fn connections_survive_a_restart_and_old_rows_go() {
    let f = Fixture::new().await;
    let (tokens, connection) = f.connect(T0).await;
    let mut visitor = f.approved().await;
    visitor.visitor_proof = Some(vec![1; 32]);
    let visitor = given(f.connect_as(&visitor, T0).await);
    let visitor = f.open(&visitor.access, T0).await.id;

    let again = Store::open(f.root.path()).await.unwrap();
    schema(&again.app_pool).await.unwrap();
    let standing = check(&again, &tokens.access, RESOURCE, T0 + 1)
        .await
        .unwrap();
    assert!(matches!(standing, Some(Standing::Open(_))));

    // Used tokens stay a week, so a second use is still recognised.
    given(f.renew(&tokens.refresh, T0 + 10).await);
    pass(&f.store, T0 + 6 * DAY).await.unwrap();
    let rows = f.tokens_of(&connection.id).await;
    pass(&f.store, T0 + 10 + 7 * DAY).await.unwrap();
    assert!(f.tokens_of(&connection.id).await < rows);
    assert_eq!(f.ended(&connection.id).await, None);

    let over = T0 + 31 * DAY;
    pass(&f.store, over).await.unwrap();
    assert_eq!(f.ended(&connection.id).await, Some(EndReason::Expired));
    let later = over + 30 * DAY;
    pass(&f.store, later).await.unwrap();
    // Its work is not known to be stopped yet.
    assert!(crate::store::connection(&f.store, &connection.id)
        .await
        .unwrap()
        .is_some());
    sqlx::query("UPDATE outside_connections SET stopped_at=?")
        .bind(over)
        .execute(&f.store.app_pool)
        .await
        .unwrap();
    pass(&f.store, later).await.unwrap();
    assert!(crate::store::connection(&f.store, &connection.id)
        .await
        .unwrap()
        .is_none());
    // A visitor's row is its way back to its chats.
    assert!(crate::store::connection(&f.store, &visitor)
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn a_new_short_name_ends_what_was_connected_at_the_old_address() {
    let f = Fixture::new().await;
    let common = Approved {
        resource: "https://app.example/mcp".into(),
        ..f.approved().await
    };
    let late = issue_code(&f.store, &f.approved().await, T0).await.unwrap();
    let (tokens, connection) = f.connect(T0).await;
    let code = issue_code(&f.store, &common, T0).await.unwrap();
    let sent = Exchange {
        resource: &common.resource,
        ..sent(&code)
    };
    let kept = given(exchange(&f.store, &sent, T0).await.unwrap());

    called(&f.store, "other-name").await;
    let ended = Some(Standing::Ended(EndReason::AddressChanged));
    assert_eq!(f.check(&tokens.access, T0 + 1).await, ended);
    assert_eq!(
        f.ended(&connection.id).await,
        Some(EndReason::AddressChanged)
    );
    assert_eq!(
        refused(f.collect(&late, T0 + 1).await),
        Refusal::InvalidGrant
    );
    // The common address names no agent, so its connections go on.
    let standing = check(&f.store, &kept.access, &common.resource, T0 + 1).await;
    assert!(matches!(standing.unwrap(), Some(Standing::Open(_))));
}
