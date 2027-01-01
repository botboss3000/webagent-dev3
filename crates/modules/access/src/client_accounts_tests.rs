//! Who reaches which agent when clients have accounts of their own.
use crate::authority::{AccessBlock, Refusal};
use crate::client_accounts::{OpenAccounts, Opening};
use crate::storage::integration_tests::{Codec, Fixture};
use crate::storage::{RecordCodec, Repository};
use crate::Relationship;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use webagent_accounts::groups::AccountsId;

const A: &str = "acc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "acc_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const APP: &str = "app_accounts";
const AGENT: &str = "agent_x";

struct Group<'a>(SqlitePool, &'a Codec);
impl webagent_accounts::RecordCodec for Group<'_> {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        self.1.seal(value)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        self.1.unseal(value)
    }
    fn seal_app(&self, value: &Value) -> Result<Vec<u8>> {
        self.1.seal(value)
    }
    fn unseal_app(&self, value: &[u8]) -> Result<Value> {
        self.1.unseal(value)
    }
}
impl OpenAccounts for Group<'_> {
    fn pool(&self) -> &SqlitePool {
        &self.0
    }
}
fn open(codec: &Codec, id: AccountsId) -> Opening<'_> {
    Box::pin(async move {
        let pool = codec.groups.lock().unwrap().get(id.as_str()).cloned();
        let pool = pool.ok_or_else(|| anyhow!("The group cannot be opened"))?;
        Ok(Box::new(Group(pool, codec)) as Box<dyn OpenAccounts + '_>)
    })
}

async fn file(path: std::path::PathBuf) -> SqlitePool {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true);
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap()
}

/// The app's people, two clients' people with the same names, and `agent_x` of `owner`.
struct Clients {
    f: Fixture,
    agent: SqlitePool,
}
impl Clients {
    async fn new() -> Self {
        let f = Fixture::new().await;
        f.add_guest_tier();
        let agent = file(f.root.path().join("agent_x.db")).await;
        sqlx::raw_sql("CREATE TABLE agents(id TEXT PRIMARY KEY,status TEXT,metadata BLOB,revision INTEGER,updated_at INTEGER,accounts_id TEXT NOT NULL DEFAULT 'app_accounts');
            CREATE TABLE agent_memberships(user_id TEXT,agent_id TEXT,value BLOB,PRIMARY KEY(user_id,agent_id));
            CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB);")
            .execute(&agent).await.unwrap();
        sqlx::query("INSERT INTO agent_directory VALUES(?,'owner')")
            .bind(AGENT)
            .execute(&f.app)
            .await
            .unwrap();
        let metadata = json!({"owner_id":"owner","member_access":{"visitor_access":true}});
        sqlx::query(
            "INSERT INTO agents(id,status,metadata,revision,updated_at) VALUES(?,'active',?,1,0)",
        )
        .bind(AGENT)
        .bind(f.codec.seal(&metadata).unwrap())
        .execute(&agent)
        .await
        .unwrap();
        for group in [A, B] {
            let pool = file(f.root.path().join(group)).await;
            sqlx::query("CREATE TABLE user_accounts(user_id TEXT PRIMARY KEY,username TEXT,value BLOB,auth_epoch INTEGER NOT NULL DEFAULT 0)")
                .execute(&pool).await.unwrap();
            f.codec.groups.lock().unwrap().insert(group.into(), pool);
        }
        let all = Self { f, agent };
        for user in ["owner", "joined", "added", "operator"] {
            all.person(APP, user, "user", "free").await;
        }
        all.person(APP, "app_guest", "guest", "anonymous").await;
        for (group, letter) in [(A, "a"), (B, "b")] {
            all.person(group, &format!("{letter}_member"), "user", "free")
                .await;
            all.person(group, &format!("{letter}_guest"), "guest", "anonymous")
                .await;
        }
        all
    }
    fn pool(&self, group: &str) -> SqlitePool {
        if group == APP {
            return self.f.accounts.clone();
        }
        self.f.codec.groups.lock().unwrap()[group].clone()
    }
    async fn person(&self, group: &str, user: &str, role: &str, tier: &str) {
        let value = json!({"user_id":user,"username":user,"status":"active","role":role,
            "tier_id":tier,"access_revision":1,"generation":"initial","is_approved":true});
        sqlx::query("INSERT OR REPLACE INTO user_accounts(user_id,username,value) VALUES(?,?,?)")
            .bind(user)
            .bind(user)
            .bind(self.f.codec.seal(&value).unwrap())
            .execute(&self.pool(group))
            .await
            .unwrap();
        sqlx::query("INSERT OR REPLACE INTO account_index(user_id,accounts_id) VALUES(?,?)")
            .bind(user)
            .bind(group)
            .execute(&self.f.app)
            .await
            .unwrap();
    }
    async fn link(&self, accounts: &str) {
        sqlx::query("UPDATE agents SET accounts_id=?,revision=revision+1")
            .bind(accounts)
            .execute(&self.agent)
            .await
            .unwrap();
    }
    async fn row(&self, user: &str, fields: Value) {
        let mut value = json!({"user_id":user,"agent_id":AGENT,"revision":1});
        for (key, field) in fields.as_object().unwrap() {
            value[key] = field.clone();
        }
        sqlx::query("INSERT OR REPLACE INTO agent_memberships VALUES(?,?,?)")
            .bind(user)
            .bind(AGENT)
            .bind(self.f.codec.seal(&value).unwrap())
            .execute(&self.agent)
            .await
            .unwrap();
    }
    fn repo(&self) -> Repository<'_, Codec> {
        let f = &self.f;
        Repository::new(
            f.root.path(),
            &f.app,
            &f.accounts,
            &self.agent,
            AGENT,
            "owner",
            &f.codec,
        )
        .with_groups(open)
    }
    /// Everybody `live_access` admits; the other two answers have to agree with it.
    async fn admitted(&self) -> Vec<&'static str> {
        let repo = self.repo();
        let mut found = Vec::new();
        for user in [
            "admin",
            "owner",
            "operator",
            "added",
            "joined",
            "app_guest",
            "a_member",
            "a_guest",
            "b_member",
            "b_guest",
        ] {
            let access = repo.live_access(user, AGENT).await.unwrap();
            let membership = repo.resolved_membership(user, AGENT).await.unwrap();
            assert_eq!(
                access.admitted(),
                membership.is_some_and(|row| row["relationship"] != "revoked"),
                "{user}"
            );
            let authority = repo.agent_authority(user, AGENT).await.unwrap();
            if !access.admitted() {
                assert_eq!(authority["can_manage"], false, "{user}");
                assert_eq!(authority["can_use"], false, "{user}");
            }
            if access.blocked == Some(AccessBlock::OtherAccounts) {
                assert!(!access.admitted(), "{user}");
                assert_eq!(access.relationship, Relationship::Revoked);
                assert_eq!(access.refusal, Some(Refusal::AccessLost));
                assert!(!access.agent_administrator);
            }
            if access.admitted() {
                found.push(user);
            }
        }
        found
    }
}

#[tokio::test]
async fn each_group_reaches_only_its_own_agents_and_app_people_only_when_added() {
    let all = Clients::new().await;
    let member = |level: &str| json!({"relationship":"member","capability_level_id":level,"origin":"explicit"});
    all.row("added", member("member")).await;
    let mut operator = member("member");
    operator["agent_administrator"] = json!(true);
    all.row("operator", operator).await;
    // Written by a visit, before the agent got accounts of its own.
    let visit =
        json!({"relationship":"member","capability_level_id":"member","origin":"app_login"});
    all.row("joined", visit).await;
    // A widget guest's own row, and a guest somebody raised.
    for guest in ["app_guest", "a_guest", "b_guest"] {
        all.row(guest, json!({"relationship":"caller","origin":"explicit"}))
            .await;
    }
    assert_eq!(
        all.admitted().await,
        ["admin", "owner", "operator", "added", "joined", "app_guest"]
    );
    all.link(A).await;
    let of_a = ["admin", "owner", "operator", "added", "a_member", "a_guest"];
    assert_eq!(all.admitted().await, of_a);
    all.row("app_guest", member("member")).await;
    assert_eq!(all.admitted().await, of_a, "a raised guest of the app");
    // An earlier look at the same people changes nothing.
    assert_eq!(all.admitted().await, of_a);
    all.link(B).await;
    assert_eq!(
        all.admitted().await,
        ["admin", "owner", "operator", "added", "b_member", "b_guest"]
    );
    let manages = all.repo().agent_authority("operator", AGENT).await.unwrap();
    assert_eq!(manages["can_manage"], true);
    for unknown in ["", "other", "acc_1"] {
        all.link(unknown).await;
        assert!(all.repo().live_access("owner", AGENT).await.is_err());
        assert!(all.repo().agent_owner(AGENT).await.is_err());
    }
}

#[tokio::test]
async fn a_client_account_never_owns_or_runs_an_agent() {
    let all = Clients::new().await;
    all.link(A).await;
    for forged in [
        json!({"relationship":"member","agent_administrator":true,"origin":"explicit"}),
        json!({"relationship":"owner","origin":"explicit"}),
    ] {
        all.row("a_member", forged).await;
        assert!(!all.admitted().await.contains(&"a_member"));
    }
    // The records name a client account as the owner.
    sqlx::query("UPDATE agent_directory SET owner_id='a_member' WHERE id=?")
        .bind(AGENT)
        .execute(&all.f.app)
        .await
        .unwrap();
    sqlx::query("UPDATE agents SET metadata=?")
        .bind(all.f.codec.seal(&json!({"owner_id":"a_member"})).unwrap())
        .execute(&all.agent)
        .await
        .unwrap();
    let access = all.repo().live_access("a_member", AGENT).await.unwrap();
    assert_eq!(access.blocked, Some(AccessBlock::OtherAccounts));
    let authority = all.repo().agent_authority("a_member", AGENT).await.unwrap();
    assert_eq!(authority["can_manage"], false);
    // Nor does such an agent serve anybody else: its owner is no app account.
    let guest = all.repo().live_access("a_guest", AGENT).await.unwrap();
    assert!(guest.blocked.is_some());
}

#[tokio::test]
async fn a_client_file_that_names_an_administrator_or_a_paid_level_is_refused() {
    let all = Clients::new().await;
    all.link(A).await;
    for (role, tier) in [
        ("administrator", "administrator"),
        ("user", "administrator"),
        ("administrator", "free"),
        ("user", "plus"),
    ] {
        all.person(A, "a_member", role, tier).await;
        let repo = all.repo();
        assert!(repo.live_access("a_member", AGENT).await.is_err());
        assert!(repo.agent_authority("a_member", AGENT).await.is_err());
        assert!(repo.resolved_membership("a_member", AGENT).await.is_err());
    }
}

#[tokio::test]
async fn a_record_that_names_somebody_else_gives_nothing() {
    let all = Clients::new().await;
    all.link(A).await;
    for named in [
        json!({"user_id":"admin"}),
        json!({"user_id":"a_guest","username":"a_guest","status":"active","role":"guest",
            "tier_id":"anonymous","access_revision":1,"is_approved":true}),
    ] {
        sqlx::query("UPDATE user_accounts SET value=? WHERE user_id='a_member'")
            .bind(all.f.codec.seal(&named).unwrap())
            .execute(&all.pool(A))
            .await
            .unwrap();
        let repo = all.repo();
        assert!(repo.live_access("a_member", AGENT).await.is_err());
        assert!(repo.agent_authority("a_member", AGENT).await.is_err());
        assert!(repo.resolved_membership("a_member", AGENT).await.is_err());
        assert!(repo.account_of("a_member").await.is_err());
    }
}

#[tokio::test]
async fn nobody_outside_the_agents_accounts_is_given_a_level() {
    let all = Clients::new().await;
    all.link(A).await;
    let repo = all.repo();
    let give = |user: &'static str, level: &'static str| {
        repo.manage_agent_member("owner", user, AGENT, Some(level), false, 0)
    };
    for (user, level) in [
        ("b_member", "member"),
        ("b_guest", "visitor"),
        ("app_guest", "member"),
        ("a_member", "operator"),
    ] {
        let refused = give(user, level).await.unwrap_err().to_string();
        assert_eq!(refused, "This agent uses other accounts", "{user}");
    }
    for (user, level) in [
        ("a_member", "member"),
        ("joined", "member"),
        ("added", "operator"),
    ] {
        give(user, level).await.unwrap();
        assert!(all.admitted().await.contains(&user), "{user}");
    }
    // A client account gives nobody a level, whatever its row says.
    all.row(
        "a_member",
        json!({"relationship":"member","agent_administrator":true,"origin":"explicit"}),
    )
    .await;
    let by_client =
        repo.manage_agent_member("a_member", "a_guest", AGENT, Some("member"), false, 0);
    assert!(by_client.await.is_err());
    // Blocking stays possible for somebody who may not come in any more.
    repo.manage_agent_member("owner", "app_guest", AGENT, None, true, 0)
        .await
        .unwrap();
    // The automatic write for a guest asks the same.
    let automatic = repo.set_agent_membership("b_guest", AGENT, Relationship::Caller, 0);
    assert!(automatic.await.is_err());
    repo.set_agent_membership("a_guest", AGENT, Relationship::Caller, 0)
        .await
        .unwrap();
    let raised = repo.assign_capability_level("owner", "a_guest", AGENT, "member", 1);
    assert_eq!(raised.await.unwrap()["capability_level_id"], "member");
}

#[tokio::test]
async fn a_group_that_cannot_be_read_is_an_error_and_only_for_its_own_people() {
    let all = Clients::new().await;
    all.link(A).await;
    all.f.codec.groups.lock().unwrap().remove(A);
    let repo = all.repo();
    assert!(repo.live_access("a_member", AGENT).await.is_err());
    assert!(repo.resolved_membership("a_member", AGENT).await.is_err());
    assert!(repo.live_access("owner", AGENT).await.unwrap().admitted());
    assert!(!repo
        .live_access("b_member", AGENT)
        .await
        .unwrap()
        .admitted());
    // An index entry without an account gives nothing.
    sqlx::query("INSERT INTO account_index(user_id,accounts_id) VALUES('b_nobody',?)")
        .bind(B)
        .execute(&all.f.app)
        .await
        .unwrap();
    assert!(repo.live_access("b_nobody", AGENT).await.is_err());
    // `admin` is the app's own, whatever the index says.
    sqlx::query("INSERT OR REPLACE INTO account_index(user_id,accounts_id) VALUES('admin',?)")
        .bind(B)
        .execute(&all.f.app)
        .await
        .unwrap();
    assert!(repo.live_access("admin", AGENT).await.unwrap().admitted());
}

#[tokio::test]
async fn a_kept_look_of_a_client_account_never_hides_a_change() {
    let all = Clients::new().await;
    all.link(A).await;
    let repo = all.repo();
    assert!(repo
        .live_access("a_member", AGENT)
        .await
        .unwrap()
        .admitted());
    let mut account = json!({"user_id":"a_member","username":"a_member","status":"suspended",
        "role":"user","tier_id":"free","access_revision":2,"is_approved":true});
    let save = |account: &Value| {
        sqlx::query("UPDATE user_accounts SET value=? WHERE user_id='a_member'")
            .bind(all.f.codec.seal(account).unwrap())
    };
    save(&account).execute(&all.pool(A)).await.unwrap();
    assert!(!repo
        .live_access("a_member", AGENT)
        .await
        .unwrap()
        .admitted());
    account["status"] = json!("active");
    save(&account).execute(&all.pool(A)).await.unwrap();
    assert!(repo
        .live_access("a_member", AGENT)
        .await
        .unwrap()
        .admitted());
    // The owner's file changes instead.
    let owner = json!({"user_id":"owner","username":"owner","status":"suspended","role":"user",
        "tier_id":"free","access_revision":2,"is_approved":true});
    sqlx::query("UPDATE user_accounts SET value=? WHERE user_id='owner'")
        .bind(all.f.codec.seal(&owner).unwrap())
        .execute(&all.f.accounts)
        .await
        .unwrap();
    let access = repo.live_access("a_member", AGENT).await.unwrap();
    assert_eq!(access.blocked, Some(AccessBlock::OwnerNotActive));
}

#[tokio::test]
async fn a_change_of_a_level_reaches_the_clients_people_on_it() {
    let all = Clients::new().await;
    for group in [A, B] {
        sqlx::query("INSERT INTO account_groups VALUES(?,'owner','file','in_use')")
            .bind(group)
            .execute(&all.f.app)
            .await
            .unwrap();
    }
    let repo = all.repo();
    let on_free = repo.tier_user_ids("free").await.unwrap();
    for user in ["joined", "a_member", "b_member"] {
        assert!(on_free.iter().any(|id| id == user), "{user}");
    }
    assert!(!on_free.iter().any(|id| id == "a_guest"));
    let revision = || async {
        let account = repo.account_of("a_member").await.unwrap().unwrap();
        account["access_revision"].as_u64().unwrap()
    };
    let before = revision().await;
    repo.tier_clients("free", true).await.unwrap();
    assert_eq!(revision().await, before + 1);
    repo.tier_clients("anonymous", true).await.unwrap();
    assert_eq!(revision().await, before + 1);
    // One group that cannot be opened keeps nobody else from it.
    all.f.codec.groups.lock().unwrap().remove(B);
    repo.tier_clients("free", true).await.unwrap();
    assert_eq!(revision().await, before + 2);
    let on_free = repo.tier_user_ids("free").await.unwrap();
    assert!(!on_free.iter().any(|id| id == "b_member"));
}
