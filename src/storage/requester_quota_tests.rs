//! Tests of `webagent_storage_host::requester_quota` that open the whole app's `Store`.
use super::*;
use crate::agent_storage::AgentStorageStoreExt;
use crate::store::session::ChatSessionStoreExt;
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore, CapabilityStore};
use webagent_storage_host::requester_quota::{reconcile_flight, LEFT_BEHIND_SECONDS};

#[cfg(test)]
mod slot_index_tests {
    use super::*;

    /// SLOT-INDEXES: the run path's statements on `requester_run_slots` read an index, never
    /// the whole table: the reconcile pass (held and set-aside slots of one account), the
    /// claim's place in line (and among the agent's people at once), the set-aside list and
    /// each admission's next sequence number. The per-session release keeps its session index.
    async fn assert_plans_use_indexes() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store.requester_slots_schema().await.unwrap();
        // EXPLAIN QUERY PLAN plans with the schema its connection loaded earlier and never
        // reloads it, so a pooled connection that read the schema while `create_requester_slots`
        // was still adding indexes (the pool opens a second connection when other work holds the
        // first) reports a plan without them: "SEARCH requester_run_slots" for the sequence
        // statement, seen in the full suite only. Each plan is read on a connection opened now.
        let path = root.path().join("db/app.db");
        let plan = |sql: &'static str| {
            let path = path.clone();
            async move {
                use sqlx::ConnectOptions;
                let mut connection = sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(path)
                    .connect()
                    .await
                    .unwrap();
                let rows: Vec<(i64, i64, i64, String)> =
                    sqlx::query_as(&format!("EXPLAIN QUERY PLAN {sql}"))
                        .fetch_all(&mut connection)
                        .await
                        .unwrap();
                rows.into_iter()
                    .map(|row| row.3)
                    .collect::<Vec<_>>()
                    .join(" | ")
            }
        };
        for sql in [
            "SELECT run_id FROM requester_run_slots WHERE owner_id=? AND released=0",
            "SELECT run_id FROM requester_run_slots WHERE owner_id=? AND released=2",
            "SELECT COUNT(*) FROM requester_run_slots WHERE released=0 AND admin=0 AND paid=0 AND sequence <= (SELECT sequence FROM requester_run_slots WHERE run_id=?)",
            "SELECT run_id,owner_id FROM requester_run_slots WHERE released=2",
            "SELECT COALESCE(MAX(sequence),0)+1 FROM requester_run_slots",
            "SELECT COUNT(*) FROM (SELECT MIN(sequence) AS first FROM requester_run_slots WHERE agent_id=? AND released=0 AND admin=0 AND requester_id<>? GROUP BY requester_id) WHERE first < (SELECT MIN(sequence) FROM requester_run_slots WHERE agent_id=? AND released=0 AND requester_id=(SELECT requester_id FROM requester_run_slots WHERE run_id=?))",
        ] {
            let found = plan(sql).await;
            assert!(found.contains("INDEX"), "{sql}: {found}");
            assert!(
                !found.contains("SCAN requester_run_slots"),
                "{sql}: {found}"
            );
        }
        let session = plan(
            "UPDATE requester_run_slots SET released=1 WHERE session_id=? AND owner_id=? AND released<>1",
        )
        .await;
        assert!(session.contains("requester_run_slots_session"), "{session}");
    }

    #[tokio::test]
    async fn run_path_slot_statements_use_an_index() {
        assert_plans_use_indexes().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_storage::AgentStorageStoreExt;
    use crate::store::session::ChatSessionStoreExt;
    async fn setup() -> (tempfile::TempDir, Store, Store, String) {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("root", "long-hash-placeholder", "generation")
            .await
            .unwrap();
        // One run at once on the default agent for its members and visitors: the limit these
        // cross-owner races must hold (a person's own tier no longer limits it, 11-23 2:40 PM).
        level_runs(&store, "shared_default", 1).await;
        let mut ids = Vec::new();
        for name in ["first-owner", "second-owner", "requester"] {
            let account = store
                .create_user_account(name, "long-hash-placeholder")
                .await
                .unwrap();
            let id = account["user_id"].as_str().unwrap().to_owned();
            store
                .update_account_access(&id, 1, crate::access::AccountStatus::Active, "free")
                .await
                .unwrap();
            ids.push(id);
        }
        let one = store.for_user(&ids[0]).await.unwrap();
        let two = store.for_user(&ids[1]).await.unwrap();
        for owner in [&one, &two] {
            owner
                .put(
                    "session:s",
                    &json!({"id":"s","agent_id":"shared_default","status":"active"}),
                )
                .await
                .unwrap();
        }
        (root, one, two, ids[2].clone())
    }
    fn run(rid: &str, actor: &str) -> Value {
        json!({"id":rid,"session_id":"s","agent_id":"shared_default","requester_user_id":actor,"status":"queued","generation":"","input":[]})
    }
    /// Set the member and visitor levels' runs at once on `agent`.
    async fn level_runs(store: &Store, agent: &str, runs: u32) {
        for id in ["member", "visitor"] {
            let levels = store.capability_levels(agent).await.unwrap();
            let mut level = levels.levels[id].clone();
            level.runs_at_once = Some(runs);
            store
                .save_capability_level(agent, level, levels.revision)
                .await
                .unwrap();
        }
    }
    /// Board note delivery finds a chat's account from its runs' slot rows, read from the shared
    /// database without opening any account; a chat with no run is not known there.
    #[tokio::test]
    async fn a_chats_accounts_are_named_by_its_run_slots() {
        use webagent_engine::runtime::ports::ScopedStorage as _;
        let (_root, one, two, actor) = setup().await;
        assert!((&one).session_accounts("s").await.unwrap().is_empty());
        one.reserve_requester_run(&run("first", &actor))
            .await
            .unwrap();
        assert_eq!(
            (&two).session_accounts("s").await.unwrap(),
            [one.current_user_id()]
        );
        // A second run of the chat stored in another account names that account too.
        two.reserve_requester_run(&run("second", one.current_user_id()))
            .await
            .unwrap();
        let mut both = vec![one.current_user_id(), two.current_user_id()];
        both.sort_unstable();
        assert_eq!((&one).session_accounts("s").await.unwrap(), both);
        assert!((&one).session_accounts("other").await.unwrap().is_empty());
    }
    #[tokio::test]
    async fn concurrent_cross_owner_reservations_enforce_requester_cap_and_retry_after_reopen() {
        let (root, one, two, actor) = setup().await;
        let a = run("first", &actor);
        let b = run("second", &actor);
        let (a_result, b_result) =
            tokio::join!(one.reserve_requester_run(&a), two.reserve_requester_run(&b));
        assert_eq!(a_result.is_ok() as u8 + b_result.is_ok() as u8, 1);
        let (winner, rid) = if a_result.is_ok() {
            (&one, "first")
        } else {
            (&two, "second")
        };
        // No canonical write: absence cannot safely release an in-flight reservation.
        let fresh = Store::open(root.path()).await.unwrap();
        let reopened = fresh.for_user(winner.current_user_id()).await.unwrap();
        reopened
            .reserve_requester_run(&run(rid, &actor))
            .await
            .unwrap();
        assert!(fresh
            .for_user(if winner.current_user_id() == one.current_user_id() {
                two.current_user_id()
            } else {
                one.current_user_id()
            })
            .await
            .unwrap()
            .reserve_requester_run(&run("third", &actor))
            .await
            .unwrap_err()
            .to_string()
            .contains("Account run limit"));
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM requester_run_slots WHERE requester_id=? AND released=0",
        )
        .bind(&actor)
        .fetch_one(&fresh.app_pool)
        .await
        .unwrap();
        assert_eq!(count, 1);
        let mut terminal = run(rid, &actor);
        terminal["status"] = json!("cancelled");
        reopened
            .put(&format!("run:{rid}"), &terminal)
            .await
            .unwrap();
        reopened.reconcile_requester_slots().await.unwrap();
        two.reserve_requester_run(&run("after-terminal", &actor))
            .await
            .unwrap();
    }
    #[tokio::test]
    async fn unrelated_owner_runs_do_not_consume_requester_capacity_and_legacy_runs_are_counted() {
        let (_root, one, two, actor) = setup().await;
        let owner_run = run("owner-only", one.current_user_id());
        one.reserve_requester_run(&owner_run).await.unwrap();
        one.put("run:owner-only", &owner_run).await.unwrap();
        two.reserve_requester_run(&run("participant", &actor))
            .await
            .unwrap();
        assert!(one
            .reserve_requester_run(&run("second-participant", &actor))
            .await
            .is_err());
        let mut done = run("participant", &actor);
        done["status"] = json!("cancelled");
        two.put("run:participant", &done).await.unwrap();
        two.reconcile_requester_slots().await.unwrap();
        let legacy = run("legacy", &actor);
        one.put("run:legacy", &legacy).await.unwrap();
        // Admission-lock R5: a run without any slot row is counted by the next full pass
        // (periodic, after a finished run, or before a refusal), no longer by every reservation.
        two.reconcile_requester_slots().await.unwrap();
        assert!(two
            .reserve_requester_run(&run("blocked-by-legacy", &actor))
            .await
            .is_err());
    }

    // C5 fair admission. Accounts on the fresh-install "free" level (2 active runs each).
    async fn free_accounts(store: &Store, names: &[&str]) -> Vec<Store> {
        let mut owners = Vec::new();
        for name in names {
            let account = store
                .create_user_account(name, "long-hash-placeholder")
                .await
                .unwrap();
            let id = account["user_id"].as_str().unwrap().to_owned();
            store
                .update_account_access(&id, 1, crate::access::AccountStatus::Active, "free")
                .await
                .unwrap();
            let owner = store.for_user(&id).await.unwrap();
            owner
                .put(
                    "session:s",
                    &json!({"id":"s","agent_id":"shared_default","status":"active"}),
                )
                .await
                .unwrap();
            owners.push(owner);
        }
        owners
    }
    fn run_on(rid: &str, actor: &str, agent: &str) -> Value {
        json!({"id":rid,"session_id":"s","agent_id":agent,"requester_user_id":actor,"status":"queued","generation":"","input":[]})
    }
    fn set_run_limits(store: &Store, limits: Value) {
        let mut policy = store.read_access_policy().unwrap();
        policy["run_limits"] = limits;
        policy["revision"] = json!(policy["revision"].as_u64().unwrap_or(0) + 1);
        store.write_access_policy(&policy).unwrap();
    }
    async fn opened() -> (tempfile::TempDir, Store) {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("root", "long-hash-placeholder", "generation")
            .await
            .unwrap();
        (root, store)
    }
    fn capacity(ceiling: usize) -> webagent_engine::ports::Capacity {
        webagent_engine::ports::Capacity { ceiling }
    }
    /// `n` runs going in another loop process (places in `running_runs`).
    async fn going(store: &Store, n: usize) {
        store.requester_slots_schema().await.unwrap();
        for i in 0..n {
            sqlx::query("INSERT OR REPLACE INTO running_runs VALUES(?,1,'other-loop',0,0)")
                .bind(format!("going-{i}"))
                .execute(&store.app_pool)
                .await
                .unwrap();
        }
    }

    #[tokio::test]
    async fn five_free_accounts_cannot_hold_a_sixth_users_turn() {
        let (_root, store) = opened().await;
        let owners = free_accounts(&store, &["f1", "f2", "f3", "f4", "f5", "f6"]).await;
        // Account order: five accounts with two queued runs each, then the sixth with one.
        let mut queued = Vec::new();
        for (index, owner) in owners.iter().enumerate() {
            let me = owner.current_user_id().to_owned();
            for n in 0..if index < 5 { 2 } else { 1 } {
                let r = run_on(&format!("r{index}-{n}"), &me, "shared_default");
                owner.reserve_requester_run(&r).await.unwrap();
                queued.push((me.clone(), (owner.clone(), r)));
            }
        }
        // A ceiling of 24 (agent cap 12, above the 11 held slots, which count by arrival)
        // with 14 runs of other agents going and one slot kept for administrators leaves 9
        // ordinary places.
        going(&store, 14).await;
        let mut active = 0;
        let mut started = Vec::new();
        for (requester, (owner, r)) in webagent_engine::runtime::scheduler::fair_order(queued, None)
        {
            if owner
                .requester_claim_ready_within(&r, "loop-test", capacity(24))
                .await
                .unwrap()
            {
                active += 1;
                started.push(requester);
            }
        }
        assert_eq!(active, 9, "the reserved administrator slot stays free");
        let sixth = owners[5].current_user_id();
        assert!(
            started.iter().take(6).any(|r| r == sixth),
            "the sixth user starts in the first round"
        );
        for owner in &owners {
            let held = started
                .iter()
                .filter(|r| *r == owner.current_user_id())
                .count();
            assert!(held <= 2);
        }
    }

    #[tokio::test]
    async fn an_agents_visitors_stay_within_its_cap_and_administrators_are_exempt() {
        let (_root, store) = opened().await;
        let visitors = free_accounts(&store, &["v1", "v2", "v3"]).await;
        let runs: Vec<Value> = visitors
            .iter()
            .enumerate()
            .map(|(i, v)| run_on(&format!("visit-{i}"), v.current_user_id(), "shared_default"))
            .collect();
        for (visitor, r) in visitors.iter().zip(&runs) {
            visitor.reserve_requester_run(r).await.unwrap();
        }
        // Ceiling 4: the default agent cap is half of it, 2.
        let ready =
            |i: usize| visitors[i].requester_claim_ready_within(&runs[i], "loop-test", capacity(4));
        assert!(ready(0).await.unwrap());
        assert!(ready(1).await.unwrap());
        assert!(
            !ready(2).await.unwrap(),
            "the third visitor waits for the agent cap"
        );
        let admin_run = run_on("admin-run", store.current_user_id(), "shared_default");
        store.reserve_requester_run(&admin_run).await.unwrap();
        assert!(store
            .requester_claim_ready_within(&admin_run, "loop-test", capacity(4))
            .await
            .unwrap());
        // The first visitor's run ends (its loop gives its place back): the third one's turn.
        let mut done = runs[0].clone();
        done["status"] = json!("completed");
        visitors[0].put("run:visit-0", &done).await.unwrap();
        visitors[0].reconcile_requester_slots().await.unwrap();
        visitors[0].release_run_place("visit-0").await.unwrap();
        assert!(ready(2).await.unwrap());
    }

    /// The fault of 11-24: a deleted chat's runs kept their slots, so other people's runs on
    /// the agent waited behind them for ever. Deleting the chat gives its slots back.
    #[tokio::test]
    async fn a_deleted_chats_run_slots_no_longer_hold_the_agents_line() {
        let (_root, store) = opened().await;
        let people = free_accounts(&store, &["d1", "d2"]).await;
        let (gone, waiting) = (&people[0], &people[1]);
        gone.put(
            "session:d",
            &json!({"id":"d","agent_id":"shared_default","status":"active","metadata_revision":0}),
        )
        .await
        .unwrap();
        for rid in ["deleted-0", "deleted-1"] {
            let mut r = run_on(rid, gone.current_user_id(), "shared_default");
            r["session_id"] = json!("d");
            gone.reserve_requester_run(&r).await.unwrap();
            gone.put(&format!("run:{rid}"), &r).await.unwrap();
        }
        let mine = run_on("waits", waiting.current_user_id(), "shared_default");
        waiting.reserve_requester_run(&mine).await.unwrap();
        // Ceiling 4: the agent cap is 2, and the other chat's two runs hold both places.
        let ready = || waiting.requester_claim_ready_within(&mine, "loop-test", capacity(4));
        assert!(!ready().await.unwrap());
        gone.delete_agent_session("d").await.unwrap();
        let held: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM requester_run_slots WHERE session_id='d' AND released<>1",
        )
        .fetch_one(&store.app_pool)
        .await
        .unwrap();
        assert_eq!(held, 0);
        assert!(ready().await.unwrap());
    }

    /// A slot whose run is in no run index is given back once it is older than an admission
    /// can take; a young one may be an admission in flight, and a pending manager review has
    /// no index row yet, so both keep theirs, as does a queued run.
    #[tokio::test]
    async fn left_behind_slots_are_given_back_only_when_old_and_runless() {
        let (_root, store) = opened().await;
        let people = free_accounts(&store, &["o1", "o2", "o3"]).await;
        let (lost, reviewed, waiting) = (&people[0], &people[1], &people[2]);
        for rid in ["lost-0", "lost-1"] {
            lost.reserve_requester_run(&run_on(rid, lost.current_user_id(), "shared_default"))
                .await
                .unwrap();
        }
        let review = run_on("review-0", reviewed.current_user_id(), "shared_default");
        reviewed.reserve_requester_run(&review).await.unwrap();
        reviewed
            .put(
                "manager_review:review-0",
                &json!({"id":"review-0","session_id":"s","status":"pending_review","run":review}),
            )
            .await
            .unwrap();
        let mine = run_on("waits", waiting.current_user_id(), "shared_default");
        waiting.reserve_requester_run(&mine).await.unwrap();
        waiting.put("run:waits", &mine).await.unwrap();
        // Ceiling 4: the agent cap is 2; two runless slots and the review are ahead.
        let ready = || waiting.requester_claim_ready_within(&mine, "loop-test", capacity(4));
        assert!(!ready().await.unwrap());
        let now = webagent_host_core::now() as i64;
        assert_eq!(store.release_left_behind_slots(now).await.unwrap(), 0);
        assert!(!ready().await.unwrap());
        let later = now + LEFT_BEHIND_SECONDS + 1;
        assert_eq!(store.release_left_behind_slots(later).await.unwrap(), 2);
        assert!(ready().await.unwrap());
        let held: Vec<String> = sqlx::query_scalar(
            "SELECT run_id FROM requester_run_slots WHERE released=0 ORDER BY run_id",
        )
        .fetch_all(&store.app_pool)
        .await
        .unwrap();
        assert_eq!(held, ["review-0", "waits"]);
    }

    /// An agent `owner` owns, whose Member level has `runs` at once, with the owner's own
    /// `member_access` limits.
    async fn owned_agent(
        store: &Store,
        owner: &Store,
        runs: Option<u32>,
        member_access: Value,
    ) -> String {
        let agent = format!("agent-{}", owner.current_user_id().to_lowercase());
        let mut levels = crate::access::capabilities::CapabilityLevels::default();
        levels.revision = 1;
        if let Some(level) = levels.levels.get_mut("member") {
            level.runs_at_once = runs;
        }
        let metadata = json!({"owner_id":owner.current_user_id(),"member_access":member_access,
            "capability_levels":levels});
        let pool = crate::agent_storage::open_agent_pool(&store.root, &agent)
            .await
            .unwrap();
        sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES(?,'Owned','','openai_subscription','fixture','active',?,1,0,0)")
            .bind(&agent)
            .bind(store.seal(&metadata).unwrap())
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
        store
            .register_agent(&agent, owner.current_user_id())
            .await
            .unwrap();
        agent
    }
    async fn join(store: &Store, users: &[Store], agent: &str) {
        for user in users {
            store
                .set_agent_membership(
                    user.current_user_id(),
                    agent,
                    crate::access::Relationship::Member,
                    0,
                )
                .await
                .unwrap();
        }
    }

    #[tokio::test]
    async fn a_level_runs_at_once_on_an_agent_refuses_a_new_run_and_queues_a_resumed_one() {
        let (_root, store) = opened().await;
        let accounts = free_accounts(&store, &["owner", "member"]).await;
        let (owner, member) = (&accounts[0], &accounts[1]);
        let agent = owned_agent(&store, owner, Some(1), json!({})).await;
        join(&store, std::slice::from_ref(member), &agent).await;
        let me = member.current_user_id().to_owned();
        let first = run_on("level-1", &me, &agent);
        member.reserve_requester_run(&first).await.unwrap();
        // Refused: a second run of this member on this agent at once.
        let refused = member
            .reserve_requester_run(&run_on("level-2", &me, &agent))
            .await;
        assert!(refused.is_err_and(|e| limit_refusal(&e)));
        // Allowed: the same member elsewhere, and the owner (an operator) on the agent.
        member
            .reserve_requester_run(&run_on("elsewhere", &me, "shared_default"))
            .await
            .unwrap();
        let mine = owner.current_user_id().to_owned();
        owner
            .reserve_requester_run(&run_on("owner-1", &mine, &agent))
            .await
            .unwrap();
        owner
            .reserve_requester_run(&run_on("owner-2", &mine, &agent))
            .await
            .unwrap();
        assert!(member
            .requester_claim_ready_within(&first, "loop-test", capacity(10))
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn visitors_of_outside_agents_take_none_of_an_agents_places_for_people() {
        let (_root, store) = opened().await;
        store.set_registration_policy("open").unwrap();
        let names: Vec<String> = (0..=20).map(|n| format!("person{n}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let accounts = free_accounts(&store, &names).await;
        let (owner, people) = accounts.split_first().unwrap();
        // 20 people in 30 days, as a Free owner's agent has.
        let limits = json!({"max_users":20,"visitor_access":true,"share_link":true});
        let agent = owned_agent(&store, owner, None, limits).await;
        join(&store, people, &agent).await;
        for n in 0..20 {
            let account = store
                .accounts_repository()
                .create_outside_guest_account(crate::access::initial_guest_access())
                .await
                .unwrap();
            let id = account["user_id"].as_str().unwrap();
            let guest = store.for_user(id).await.unwrap();
            let chat = json!({"id":"s","agent_id":agent,"status":"active"});
            guest.put("session:s", &chat).await.unwrap();
            // Its run carries no mark of the outside agent, as one it typed on the page behind
            // a link does not.
            guest
                .reserve_requester_run(&run_on(&format!("guest-{n}"), id, &agent))
                .await
                .unwrap();
        }
        let counted = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM agent_users");
        assert_eq!(counted.fetch_one(&store.app_pool).await.unwrap(), 0);
        for person in people {
            let id = person.current_user_id();
            person
                .reserve_requester_run(&run_on(&format!("run-{id}"), id, &agent))
                .await
                .unwrap();
        }
        // An app or widget guest is still one of the people, and the 20 places are taken.
        let account = store.create_guest_account().await.unwrap();
        let id = account["user_id"].as_str().unwrap();
        let guest = store.for_user(id).await.unwrap();
        let refused = guest
            .reserve_requester_run(&run_on("guest", id, &agent))
            .await;
        assert_eq!(refused.unwrap_err().to_string(), AGENT_USERS_FULL);
    }

    #[tokio::test]
    async fn an_agent_takes_new_people_up_to_its_limits_and_keeps_those_it_has() {
        let (_root, store) = opened().await;
        let names = ["owner", "p1", "p2", "p3", "p4"];
        let accounts = free_accounts(&store, &names).await;
        // The owner allows 2 people at once and 3 in 30 days (a fresh install's Free has none).
        let agent = owned_agent(
            &store,
            &accounts[0],
            None,
            json!({"max_users":3,"max_users_at_once":2}),
        )
        .await;
        join(&store, &accounts[1..], &agent).await;
        let id = |i: usize| accounts[i].current_user_id().to_owned();
        let p1 = run_on("p1-a", &id(1), &agent);
        accounts[1].reserve_requester_run(&p1).await.unwrap();
        accounts[2]
            .reserve_requester_run(&run_on("p2-a", &id(2), &agent))
            .await
            .unwrap();
        // Admitted, not refused: a third person at once (the owner's 2) waits in line, counted as
        // the third person of the last 30 days.
        let p3 = run_on("p3-a", &id(3), &agent);
        accounts[3].reserve_requester_run(&p3).await.unwrap();
        let ready = |i: usize, run: Value| {
            let account = &accounts[i];
            async move {
                account
                    .requester_claim_ready_within(&run, "loop-test", capacity(10))
                    .await
                    .unwrap()
            }
        };
        assert!(ready(1, p1.clone()).await);
        assert!(!ready(3, p3.clone()).await);
        // Allowed: a person already served adds a run (Free's tier allows 2 runs at once).
        let p1b = run_on("p1-b", &id(1), &agent);
        accounts[1].reserve_requester_run(&p1b).await.unwrap();
        assert!(ready(1, p1b).await);
        // p1 finishes everything: p3's place opens.
        for rid in ["p1-a", "p1-b"] {
            let mut done = run_on(rid, &id(1), &agent);
            done["status"] = json!("completed");
            accounts[1].put(&format!("run:{rid}"), &done).await.unwrap();
        }
        accounts[1].reconcile_requester_slots().await.unwrap();
        assert!(ready(3, p3).await);
        // Refused: a fourth person in 30 days, though someone is free at once.
        for rid in ["p2-a", "p3-a"] {
            let i = if rid == "p2-a" { 2 } else { 3 };
            let mut done = run_on(rid, &id(i), &agent);
            done["status"] = json!("completed");
            accounts[i].put(&format!("run:{rid}"), &done).await.unwrap();
            accounts[i].reconcile_requester_slots().await.unwrap();
        }
        let full = accounts[4]
            .reserve_requester_run(&run_on("p4-a", &id(4), &agent))
            .await;
        assert_eq!(full.unwrap_err().to_string(), AGENT_USERS_FULL);
        // Allowed: people already counted keep working; the administrator is never counted.
        accounts[1]
            .reserve_requester_run(&run_on("p1-c", &id(1), &agent))
            .await
            .unwrap();
        let admin = store.current_user_id().to_owned();
        store
            .reserve_requester_run(&run_on("admin-a", &admin, &agent))
            .await
            .unwrap();
        // A person last seen over 30 days ago leaves the count: p4 gets in.
        sqlx::query("UPDATE agent_users SET last_active=last_active-31*86400 WHERE user_id=?")
            .bind(id(2))
            .execute(&store.app_pool)
            .await
            .unwrap();
        accounts[4]
            .reserve_requester_run(&run_on("p4-b", &id(4), &agent))
            .await
            .unwrap();
        // The owner's Dashboard and notices: each person carries the level they used, and the
        // owner was alerted at 80 and 100 percent of both limits (counts only, once a day).
        let unlevelled: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM agent_users WHERE agent_id=? AND (level_id IS NULL OR level_id='')",
        )
        .bind(&agent)
        .fetch_one(&store.app_pool)
        .await
        .unwrap();
        assert_eq!(unlevelled, 0);
        let alerts = webagent_engine::usage_ledger::current_owner_alerts(
            &store.app_pool,
            &id(0),
            webagent_engine::usage_ledger::day(webagent_host_core::now()),
        )
        .await
        .unwrap();
        let kind = |kind| webagent_engine::usage_ledger::agent_alert(kind, &agent);
        let users = kind(webagent_engine::usage_ledger::ALERT_AGENT_USERS);
        let at_once = kind(webagent_engine::usage_ledger::ALERT_AGENT_AT_ONCE);
        assert_eq!(
            alerts,
            vec![
                (users.clone(), 80, 3),
                (users, 100, 3),
                (at_once.clone(), 80, 2),
                (at_once, 100, 2)
            ]
        );
    }

    #[tokio::test]
    async fn people_past_the_at_once_limit_wait_in_arrival_order_without_expiry_across_a_restart() {
        let (root, store) = opened().await;
        let accounts = free_accounts(&store, &["owner", "p1", "p2", "p3"]).await;
        let agent = owned_agent(&store, &accounts[0], None, json!({"max_users_at_once":1})).await;
        join(&store, &accounts[1..], &agent).await;
        let id = |i: usize| accounts[i].current_user_id().to_owned();
        // Each run is saved queued, so its account's run index shows it waiting.
        let queue = |i: usize, rid: &'static str| {
            let account = &accounts[i];
            let run = run_on(rid, &id(i), &agent);
            async move {
                account.put(&format!("run:{rid}"), &run).await.unwrap();
                account.reserve_requester_run(&run).await.unwrap();
                run
            }
        };
        let (r1, r2, r3) = (
            queue(1, "p1-a").await,
            queue(2, "p2-a").await,
            queue(3, "p3-a").await,
        );
        let ready = |store: &Store, run: &Value| {
            let (store, run) = (store.clone(), run.clone());
            async move {
                store
                    .requester_claim_ready_within(&run, "loop-test", capacity(10))
                    .await
                    .unwrap()
            }
        };
        assert!(ready(&accounts[1], &r1).await);
        assert!(!ready(&accounts[2], &r2).await);
        assert!(!ready(&accounts[3], &r3).await);
        // A week later the waiting runs still hold their places: nothing expires them.
        let week = webagent_host_core::now() as i64 + 7 * 86_400;
        store.release_left_behind_slots(week).await.unwrap();
        let held: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM requester_run_slots WHERE run_id IN ('p2-a','p3-a') AND released=0",
        )
        .fetch_one(&store.app_pool)
        .await
        .unwrap();
        assert_eq!(held, 2);
        // p1 finishes; after a restart (the store opened again on the same state) the line
        // keeps its order: p2 arrived first, so p2 starts and p3 still waits.
        let mut done = r1.clone();
        done["status"] = json!("completed");
        accounts[1].put("run:p1-a", &done).await.unwrap();
        accounts[1].reconcile_requester_slots().await.unwrap();
        drop(accounts);
        drop(store);
        let reopened = Store::open(root.path()).await.unwrap();
        let p2 = reopened
            .for_user(r2["requester_user_id"].as_str().unwrap())
            .await
            .unwrap();
        let p3 = reopened
            .for_user(r3["requester_user_id"].as_str().unwrap())
            .await
            .unwrap();
        assert!(!ready(&p3, &r3).await);
        assert!(ready(&p2, &r2).await);
        let mut done = r2.clone();
        done["status"] = json!("completed");
        p2.put("run:p2-a", &done).await.unwrap();
        p2.reconcile_requester_slots().await.unwrap();
        assert!(ready(&p3, &r3).await);
    }

    /// PEOPLE-LINE: a waiting person is told their own place in the agent's people-at-once line
    /// (1 is next), from the same count the claim uses; someone being served, the owner, and a
    /// chat with no held slot get none, and places count down as the line moves.
    #[tokio::test]
    async fn a_waiting_person_is_told_their_place_in_the_people_line() {
        let (_root, store) = opened().await;
        let accounts = free_accounts(&store, &["owner", "p1", "p2", "p3"]).await;
        let agent = owned_agent(&store, &accounts[0], None, json!({"max_users_at_once":1})).await;
        join(&store, &accounts[1..], &agent).await;
        let id = |i: usize| accounts[i].current_user_id().to_owned();
        let mut runs = Vec::new();
        for (i, rid) in [(1, "line-1"), (2, "line-2"), (3, "line-3")] {
            let run = run_on(rid, &id(i), &agent);
            accounts[i].put(&format!("run:{rid}"), &run).await.unwrap();
            accounts[i].reserve_requester_run(&run).await.unwrap();
            runs.push(run);
        }
        let place = |i: usize| {
            let (store, actor) = (store.clone(), id(i));
            async move { store.people_line_place("s", &actor).await.unwrap() }
        };
        assert_eq!(
            (place(1).await, place(2).await, place(3).await),
            (None, Some(1), Some(2)),
            "p1 is served, p2 next, p3 second"
        );
        assert_eq!(
            place(0).await,
            None,
            "the owner holds no slot here and is never in line"
        );
        // The claim agrees: only p1 may start.
        assert!(accounts[1]
            .requester_claim_ready_within(&runs[0], "loop-test", capacity(10))
            .await
            .unwrap());
        assert!(!accounts[2]
            .requester_claim_ready_within(&runs[1], "loop-test", capacity(10))
            .await
            .unwrap());
        // p1 finishes: everyone moves up one place.
        let mut done = runs[0].clone();
        done["status"] = json!("completed");
        accounts[1].put("run:line-1", &done).await.unwrap();
        accounts[1].reconcile_requester_slots().await.unwrap();
        assert_eq!((place(2).await, place(3).await), (None, Some(1)));
        // An agent without a people limit shows no place.
        let open_agent = owned_agent(&store, &accounts[3], None, json!({})).await;
        let free = free_accounts(&store, &["solo"]).await;
        join(&store, &free, &open_agent).await;
        let solo = run_on("solo-1", free[0].current_user_id(), &open_agent);
        free[0].reserve_requester_run(&solo).await.unwrap();
        assert_eq!(
            store
                .people_line_place("s", free[0].current_user_id())
                .await
                .unwrap(),
            None
        );
    }

    /// PEOPLE-LINE (real visitors): a run a website page event started does not make its person
    /// count in the people line, never overtakes a typed person admitted before it, and a person
    /// runs at most one page-event run at a time on the agent; a typed "[Page event] " message is
    /// marked the same way at admission and gets exactly this, nothing more.
    #[tokio::test]
    async fn page_event_runs_take_no_place_never_overtake_and_run_one_at_a_time() {
        let (_root, store) = opened().await;
        let accounts = free_accounts(&store, &["owner", "typed-a", "typed-b", "visitor"]).await;
        let agent = owned_agent(&store, &accounts[0], None, json!({"max_users_at_once":1})).await;
        join(&store, &accounts[1..], &agent).await;
        let id = |i: usize| accounts[i].current_user_id().to_owned();
        let queue = |i: usize, rid: &'static str, page_event: bool| {
            let account = &accounts[i];
            let mut run = run_on(rid, &id(i), &agent);
            if page_event {
                run["page_event"] = json!(true);
            }
            async move {
                account.put(&format!("run:{rid}"), &run).await.unwrap();
                account.reserve_requester_run(&run).await.unwrap();
                run
            }
        };
        let ready = |i: usize, run: &Value| {
            let (store, run) = (accounts[i].clone(), run.clone());
            async move {
                store
                    .requester_claim_ready_within(&run, "loop-test", capacity(10))
                    .await
                    .unwrap()
            }
        };
        let done = |i: usize, run: &Value| {
            let (store, mut run) = (accounts[i].clone(), run.clone());
            async move {
                run["status"] = json!("completed");
                let key = format!("run:{}", run["id"].as_str().unwrap());
                store.put(&key, &run).await.unwrap();
                store.reconcile_requester_slots().await.unwrap();
            }
        };
        // A typed person is served; a page-event run of a visitor who never typed starts beside
        // them (it takes no place) and is not counted as a person.
        let a = queue(1, "typed-a-1", false).await;
        assert!(ready(1, &a).await);
        let p1 = queue(3, "page-1", true).await;
        assert!(ready(3, &p1).await, "a page-event run takes no place");
        let (_, people, _) = store.dashboard_counts(&agent, &id(0)).await.unwrap();
        assert_eq!(
            people, 1,
            "only the typed person counts as a person at once"
        );
        // A second page-event run of the same visitor waits until the first ends.
        let p2 = queue(3, "page-2", true).await;
        assert!(!ready(3, &p2).await, "one page-event run at a time");
        done(3, &p1).await;
        assert!(ready(3, &p2).await);
        done(3, &p2).await;
        // A typed person admitted first is never overtaken: B waits behind A, and a later page
        // event waits behind B, until A ends; then B starts and the page event after it.
        let b = queue(2, "typed-b-1", false).await;
        let p3 = queue(3, "page-3", true).await;
        assert!(!ready(2, &b).await);
        assert!(
            !ready(3, &p3).await,
            "a page event does not jump a waiting typed person"
        );
        assert_eq!(
            store.people_line_place("s", &id(3)).await.unwrap(),
            Some(1),
            "the page-event run waits right behind B"
        );
        done(1, &a).await;
        assert!(ready(2, &b).await);
        assert!(ready(3, &p3).await);
        // Once the visitor types, they count as a person like everyone else.
        let typed = queue(3, "visitor-typed", false).await;
        assert!(
            !ready(3, &typed).await,
            "B is served; the visitor now waits as a person"
        );
    }

    #[tokio::test]
    async fn an_administrators_run_starts_with_every_ordinary_slot_full() {
        let (_root, store) = opened().await;
        let user = &free_accounts(&store, &["busy"]).await[0];
        let mine = run_on("ordinary", user.current_user_id(), "shared_default");
        user.reserve_requester_run(&mine).await.unwrap();
        let admin_run = run_on("administrator", store.current_user_id(), "shared_default");
        store.reserve_requester_run(&admin_run).await.unwrap();
        // 9 of 10 running in other loops, 1 reserved: the ordinary run waits, the
        // administrator's starts (and takes the tenth place).
        going(&store, 9).await;
        assert!(!user
            .requester_claim_ready_within(&mine, "loop-test", capacity(10))
            .await
            .unwrap());
        assert!(store
            .requester_claim_ready_within(&admin_run, "loop-test", capacity(10))
            .await
            .unwrap());
        // The ceiling is full: no further run starts, not even an administrator's.
        let second = run_on("administrator-2", store.current_user_id(), "shared_default");
        store.reserve_requester_run(&second).await.unwrap();
        assert!(!store
            .requester_claim_ready_within(&second, "loop-test", capacity(10))
            .await
            .unwrap());
        // Two runs end (their loops give their places back): the ordinary run starts.
        store.release_run_place("going-8").await.unwrap();
        store.release_run_place("administrator").await.unwrap();
        assert!(user
            .requester_claim_ready_within(&mine, "loop-test", capacity(10))
            .await
            .unwrap());
        let places: i64 =
            sqlx::query_scalar("SELECT count(*) FROM running_runs WHERE run_id='ordinary'")
                .fetch_one(&store.app_pool)
                .await
                .unwrap();
        assert_eq!(places, 1);
        // A loop that is gone gives back every place it held.
        store
            .release_places_of_gone_loops(&["loop-test".to_owned()])
            .await
            .unwrap();
        let left: i64 = sqlx::query_scalar("SELECT count(*) FROM running_runs")
            .fetch_one(&store.app_pool)
            .await
            .unwrap();
        assert_eq!(left, 1, "only the live loop's place stays");
    }

    #[tokio::test]
    async fn a_guest_on_an_owners_agent_follows_the_owners_visitor_ceiling() {
        let (_root, store) = opened().await;
        let user = &free_accounts(&store, &["guestlike"]).await[0];
        let mut free: crate::access::Tier =
            serde_json::from_value(store.read_access_policy().unwrap()["tiers"]["free"].clone())
                .unwrap();
        free.daily_turns = Some(1);
        let revision = free.revision;
        store
            .save_entitlement_tier(free.clone(), revision)
            .await
            .unwrap();
        let pool = &store.app_pool;
        let me = user.current_user_id().to_owned();
        let mut access = store.live_access(&me, "shared_default").await.unwrap();
        let day = 20_000;
        use webagent_engine::usage_ledger::{record_on, refusal_on, Turn};
        record_on(pool, &me, Some("shared_default"), day, Turn::default())
            .await
            .unwrap();
        // A guest on an owner's agent: the guest's own daily limit still applies while the
        // owner's plan sets no visitor ceiling.
        access.principal.role = crate::access::Role::Guest;
        access.agent_owner_id = "agent-owner".into();
        access.owner_tier_id = "plus".into();
        let mut plan = free;
        plan.owner_limits = crate::access::OwnerLimits::default();
        access.owner_tier = Some(plan.clone());
        assert!(refusal_on(pool, &access, day).await.unwrap().is_some());
        // With a visitor ceiling the owner pays: that ceiling (checked per agent at message
        // admission) replaces the guest's own limit.
        plan.owner_limits.visitor_daily_turns = Some(50);
        access.owner_tier = Some(plan);
        assert!(refusal_on(pool, &access, day).await.unwrap().is_none());
        // A registered member's own limit is never replaced.
        access.principal.role = crate::access::Role::User;
        assert!(refusal_on(pool, &access, day).await.unwrap().is_some());
    }
    #[tokio::test]
    async fn daily_limits_refuse_clearly_and_allow_again_the_next_day() {
        let (_root, store) = opened().await;
        let user = &free_accounts(&store, &["daily"]).await[0];
        let mut free: crate::access::Tier =
            serde_json::from_value(store.read_access_policy().unwrap()["tiers"]["free"].clone())
                .unwrap();
        free.daily_turns = Some(2);
        let revision = free.revision;
        store.save_entitlement_tier(free, revision).await.unwrap();
        let pool = &store.app_pool;
        let me = user.current_user_id().to_owned();
        let access = store.live_access(&me, "shared_default").await.unwrap();
        let day = 20_000;
        use webagent_engine::usage_ledger::{record_on, refusal_on, Turn};
        assert!(refusal_on(pool, &access, day).await.unwrap().is_none());
        for _ in 0..2 {
            record_on(pool, &me, Some("shared_default"), day, Turn::default())
                .await
                .unwrap();
        }
        let refused = refusal_on(pool, &access, day).await.unwrap().unwrap();
        assert!(
            refused.contains("2 model turns a day") && refused.contains("00:00 UTC"),
            "{refused}"
        );
        assert!(refusal_on(pool, &access, day + 1).await.unwrap().is_none());
        // Administrators are never limited.
        let admin = store
            .live_access(store.current_user_id(), "shared_default")
            .await
            .unwrap();
        assert!(refusal_on(pool, &admin, day).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_stopped_run_gives_its_slot_back_and_waits_its_turn_when_resumed() {
        let (_root, store) = opened().await;
        level_runs(&store, "shared_default", 2).await;
        let user = &free_accounts(&store, &["resume"]).await[0];
        let me = user.current_user_id().to_owned();
        let (one, two) = (
            run_on("one", &me, "shared_default"),
            run_on("two", &me, "shared_default"),
        );
        for r in [&one, &two] {
            user.reserve_requester_run(r).await.unwrap();
            user.put(&format!("run:{}", r["id"].as_str().unwrap()), r)
                .await
                .unwrap();
        }
        let third = run_on("three", &me, "shared_default");
        assert!(user
            .reserve_requester_run(&third)
            .await
            .unwrap_err()
            .to_string()
            .contains("Account run limit"));
        // Stopping "one" releases its slot, so a new message is admitted.
        let mut stopped = one.clone();
        stopped["status"] = json!("stopped");
        user.put("run:one", &stopped).await.unwrap();
        user.reconcile_requester_slots().await.unwrap();
        user.reserve_requester_run(&third).await.unwrap();
        user.put("run:three", &third).await.unwrap();
        // Resuming "one" never fails: it takes a slot again at the end of the line and waits.
        user.put("run:one", &one).await.unwrap();
        assert!(!user
            .requester_claim_ready_within(&one, "loop-test", capacity(10))
            .await
            .unwrap());
        let held: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM requester_run_slots WHERE run_id='one' AND released=0",
        )
        .fetch_one(&store.app_pool)
        .await
        .unwrap();
        assert_eq!(held, 1);
        let mut finished = two.clone();
        finished["status"] = json!("completed");
        user.put("run:two", &finished).await.unwrap();
        user.reconcile_requester_slots().await.unwrap();
        assert!(user
            .requester_claim_ready_within(&one, "loop-test", capacity(10))
            .await
            .unwrap());
        // Approval waits keep their slot.
        let mut waiting = third.clone();
        waiting["status"] = json!("waiting_approval");
        user.put("run:three", &waiting).await.unwrap();
        user.reconcile_requester_slots().await.unwrap();
        let kept: i64 =
            sqlx::query_scalar("SELECT released FROM requester_run_slots WHERE run_id='three'")
                .fetch_one(&store.app_pool)
                .await
                .unwrap();
        assert_eq!(kept, 0);
    }

    /// An outside agent's run gives its slot back while a person has to answer, so open
    /// questions never fill the runs at once; the answer takes it again.
    #[tokio::test]
    async fn an_outside_agents_run_holds_no_slot_while_it_waits_for_the_person() {
        let (_root, store) = opened().await;
        level_runs(&store, "shared_default", 1).await;
        let user = &free_accounts(&store, &["visitor"]).await[0];
        let me = user.current_user_id().to_owned();
        let mut asked = run_on("asked", &me, "shared_default");
        asked["outside"] = json!({"kind":"ask","connection_id":"c"});
        user.reserve_requester_run(&asked).await.unwrap();
        user.put("run:asked", &asked).await.unwrap();
        let next = run_on("next", &me, "shared_default");
        assert!(user.reserve_requester_run(&next).await.is_err());
        asked["status"] = json!("waiting_approval");
        user.put("run:asked", &asked).await.unwrap();
        // The refusal's own pass sees that the first run waits.
        user.reserve_requester_run(&next).await.unwrap();
        user.put("run:next", &next).await.unwrap();
        user.reconcile_requester_slots().await.unwrap();
        assert_eq!(slot(&store, "asked").await, 2, "still set aside");
        // Decided: it is counted again, behind the run that started meanwhile.
        asked["status"] = json!("queued");
        user.put("run:asked", &asked).await.unwrap();
        assert!(!user
            .requester_claim_ready_within(&asked, "loop-test", capacity(10))
            .await
            .unwrap());
        assert_eq!(slot(&store, "asked").await, 0);
        let mut done = next.clone();
        done["status"] = json!("completed");
        user.put("run:next", &done).await.unwrap();
        user.reconcile_requester_slots().await.unwrap();
        assert!(user
            .requester_claim_ready_within(&asked, "loop-test", capacity(10))
            .await
            .unwrap());
    }

    async fn slot(store: &Store, rid: &str) -> i64 {
        sqlx::query_scalar("SELECT released FROM requester_run_slots WHERE run_id=?")
            .bind(rid)
            .fetch_one(&store.app_pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_run_in_recovery_gives_its_slot_back_and_waits_its_turn_when_retried() {
        let (_root, store) = opened().await;
        level_runs(&store, "shared_default", 2).await;
        let user = &free_accounts(&store, &["recover"]).await[0];
        let me = user.current_user_id().to_owned();
        let (one, two) = (
            run_on("one", &me, "shared_default"),
            run_on("two", &me, "shared_default"),
        );
        for r in [&one, &two] {
            user.reserve_requester_run(r).await.unwrap();
            user.put(&format!("run:{}", r["id"].as_str().unwrap()), r)
                .await
                .unwrap();
        }
        let released = |rid: &'static str| {
            let pool = store.app_pool.clone();
            async move {
                sqlx::query_scalar::<_, i64>(
                    "SELECT released FROM requester_run_slots WHERE run_id=?",
                )
                .bind(rid)
                .fetch_one(&pool)
                .await
                .unwrap()
            }
        };
        // "one" waits for a recovery decision: its slot is set aside, so a new message is admitted.
        let mut recovery = one.clone();
        recovery["status"] = json!("recovery");
        user.put("run:one", &recovery).await.unwrap();
        user.reconcile_requester_slots().await.unwrap();
        assert_eq!(released("one").await, 2);
        let third = run_on("three", &me, "shared_default");
        user.reserve_requester_run(&third).await.unwrap();
        user.put("run:three", &third).await.unwrap();
        // Retry puts it back in the queue: it holds a slot again, at the end of the line, and
        // waits behind "two" and "three" rather than exceeding the account's runs at once.
        user.put("run:one", &one).await.unwrap();
        assert!(!user
            .requester_claim_ready_within(&one, "loop-test", capacity(10))
            .await
            .unwrap());
        assert_eq!(released("one").await, 0);
        let mut finished = two.clone();
        finished["status"] = json!("completed");
        user.put("run:two", &finished).await.unwrap();
        user.reconcile_requester_slots().await.unwrap();
        assert!(user
            .requester_claim_ready_within(&one, "loop-test", capacity(10))
            .await
            .unwrap());
    }

    /// A retried recovery run cannot use its given-back place to pass the server's ceiling: it
    /// waits its turn.
    #[tokio::test]
    async fn a_retried_recovery_run_stays_within_the_ceiling() {
        let (_root, store) = opened().await;
        let owners = free_accounts(&store, &["ra", "rb"]).await;
        let (a, b) = (&owners[0], &owners[1]);
        let first = run_on("first", a.current_user_id(), "shared_default");
        a.reserve_requester_run(&first).await.unwrap();
        a.put("run:first", &first).await.unwrap();
        // A ceiling of 2 less the administrators' reserved place leaves one ordinary place.
        assert!(a
            .requester_claim_ready_within(&first, "loop-test", capacity(2))
            .await
            .unwrap());
        // It goes into recovery: the loop gives back its server place, the reconcile its slot.
        let mut recovery = first.clone();
        recovery["status"] = json!("recovery");
        a.put("run:first", &recovery).await.unwrap();
        a.release_run_place("first").await.unwrap();
        a.reconcile_requester_slots().await.unwrap();
        // Another account's run takes the one ordinary place.
        let other = run_on("other", b.current_user_id(), "shared_default");
        b.reserve_requester_run(&other).await.unwrap();
        b.put("run:other", &other).await.unwrap();
        assert!(b
            .requester_claim_ready_within(&other, "loop-test", capacity(2))
            .await
            .unwrap());
        // Retried, "first" waits behind it: the ceiling holds.
        a.put("run:first", &first).await.unwrap();
        assert!(!a
            .requester_claim_ready_within(&first, "loop-test", capacity(2))
            .await
            .unwrap());
        let mut done = other.clone();
        done["status"] = json!("completed");
        b.put("run:other", &done).await.unwrap();
        b.reconcile_requester_slots().await.unwrap();
        b.release_run_place("other").await.unwrap();
        // That place is free again, but a larger server's ordinary ceiling is full: it still waits.
        going(&store, 9).await;
        assert!(!a
            .requester_claim_ready_within(&first, "loop-test", capacity(10))
            .await
            .unwrap());
        sqlx::query("DELETE FROM running_runs WHERE run_id LIKE 'going-%'")
            .execute(&store.app_pool)
            .await
            .unwrap();
        assert!(a
            .requester_claim_ready_within(&first, "loop-test", capacity(10))
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn commands_share_a_budget_per_run_and_per_day_and_a_count_at_once() {
        let (_root, store) = opened().await;
        set_run_limits(
            &store,
            json!({"command_cpu_seconds_per_run":10,"command_cpu_seconds_per_user_day":15,
                "concurrent_commands_per_run":1,"concurrent_commands_per_user":2}),
        );
        let user = &free_accounts(&store, &["commands"]).await[0];
        let me = user.current_user_id().to_owned();
        let access = store.live_access(&me, "shared_default").await.unwrap();
        let pool = &store.app_pool;
        let day = 20_000;
        use webagent_engine::usage_ledger::{command_refusal_on, record_command_on, CommandSlot};
        assert!(command_refusal_on(pool, &access, "r1", day)
            .await
            .unwrap()
            .is_none());
        record_command_on(pool, &me, "r1", None, day, 10_000)
            .await
            .unwrap();
        let run = command_refusal_on(pool, &access, "r1", day)
            .await
            .unwrap()
            .unwrap();
        assert!(run.contains("this run's commands"), "{run}");
        assert!(command_refusal_on(pool, &access, "r2", day)
            .await
            .unwrap()
            .is_none());
        record_command_on(pool, &me, "r2", None, day, 5_000)
            .await
            .unwrap();
        let today = command_refusal_on(pool, &access, "r3", day)
            .await
            .unwrap()
            .unwrap();
        assert!(
            today.contains("today") && today.contains("00:00 UTC"),
            "{today}"
        );
        assert!(command_refusal_on(pool, &access, "r3", day + 1)
            .await
            .unwrap()
            .is_none());
        let admin = store
            .live_access(store.current_user_id(), "shared_default")
            .await
            .unwrap();
        record_command_on(
            pool,
            store.current_user_id(),
            "admin-run",
            None,
            day,
            99_000,
        )
        .await
        .unwrap();
        assert!(command_refusal_on(pool, &admin, "admin-run", day)
            .await
            .unwrap()
            .is_none());
        // At once: one per run, two per account; a finished command frees its place.
        let first = CommandSlot::take(&access, "r9").unwrap();
        assert!(CommandSlot::take(&access, "r9")
            .unwrap_err()
            .contains("this run may run 1 command"));
        let second = CommandSlot::take(&access, "r8").unwrap();
        assert!(CommandSlot::take(&access, "r7")
            .unwrap_err()
            .contains("your account may run 2 commands"));
        drop(first);
        let third = CommandSlot::take(&access, "r7").unwrap();
        drop((second, third));
    }

    #[tokio::test]
    async fn a_follow_up_review_slot_is_released_once_its_entry_is_pruned() {
        let (_root, store) = opened().await;
        let user = &free_accounts(&store, &["followups"]).await[0];
        let me = user.current_user_id().to_owned();
        let slot = format!("followup-review:{me}:s:e1");
        let queue = |entries: Value| json!({"schema_version":1,"session_id":"s","revision":0,"held":false,"entries":entries});
        user.put(
            "followup_queue:s",
            &queue(json!([{"id":"e1","status":"pending","review_status":"reviewing"}])),
        )
        .await
        .unwrap();
        user.reconcile_requester_slots().await.unwrap();
        let released = || async {
            sqlx::query_scalar::<_, i64>("SELECT released FROM requester_run_slots WHERE run_id=?")
                .bind(&slot)
                .fetch_one(&store.app_pool)
                .await
                .unwrap()
        };
        assert_eq!(released().await, 0, "a reviewing entry holds its slot");
        // The entry is pruned from its queue (C6): the slot is released, not leaked.
        user.put("followup_queue:s", &queue(json!([])))
            .await
            .unwrap();
        user.reconcile_requester_slots().await.unwrap();
        assert_eq!(released().await, 1);
    }

    /// Give the fixture policy a Plus tier above Free and set owner limits on both.
    fn owner_tiers(store: &Store, free: Value, plus: Value) {
        let mut policy = store.read_access_policy().unwrap();
        let mut plus_tier = policy["tiers"]["free"].clone();
        plus_tier["id"] = json!("plus");
        plus_tier["max_active_runs"] = json!(9);
        plus_tier["owner_limits"] = plus;
        policy["tiers"]["plus"] = plus_tier;
        policy["tiers"]["free"]["owner_limits"] = free;
        let mut order: Vec<Value> = policy["tier_order"].as_array().cloned().unwrap_or_default();
        order.retain(|tier| tier != "plus");
        order.insert(1, json!("plus"));
        policy["tier_order"] = json!(order);
        policy["revision"] = json!(policy["revision"].as_u64().unwrap_or(0) + 1);
        store.write_access_policy(&policy).unwrap();
    }

    async fn set_tier(store: &Store, user: &Store, tier: &str) {
        store
            .update_account_access(
                user.current_user_id(),
                store
                    .account_by_id(user.current_user_id())
                    .await
                    .unwrap()
                    .unwrap()["access_revision"]
                    .as_u64()
                    .unwrap(),
                crate::access::AccountStatus::Active,
                tier,
            )
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn an_owners_runs_at_once_are_shared_by_everyone_on_their_agents() {
        let (_root, store) = opened().await;
        owner_tiers(&store, json!({"runs_at_once":2}), json!({"runs_at_once":9}));
        let accounts = free_accounts(&store, &["owner", "p1", "p2", "p3"]).await;
        let agent = owned_agent(&store, &accounts[0], None, json!({})).await;
        join(&store, &accounts[1..], &agent).await;
        let id = |i: usize| accounts[i].current_user_id().to_owned();
        let one = run_on("o-1", &id(1), &agent);
        accounts[1].reserve_requester_run(&one).await.unwrap();
        accounts[2]
            .reserve_requester_run(&run_on("o-2", &id(2), &agent))
            .await
            .unwrap();
        // Refused: a third person's run, past the Free owner's 2 at once, with a clear reason.
        let full = accounts[3]
            .reserve_requester_run(&run_on("o-3", &id(3), &agent))
            .await
            .unwrap_err();
        assert_eq!(full.to_string(), OWNER_RUNS_FULL);
        assert!(limit_refusal(&full));
        // Allowed: an administrator is neither limited nor counted.
        let admin_run = run_on("o-admin", store.current_user_id(), &agent);
        store.reserve_requester_run(&admin_run).await.unwrap();
        assert!(store
            .requester_claim_ready_within(&admin_run, "loop-test", capacity(10))
            .await
            .unwrap());
        // A finished run frees a place for the next person.
        sqlx::query("UPDATE requester_run_slots SET released=1 WHERE run_id='o-1'")
            .execute(&store.app_pool)
            .await
            .unwrap();
        let three = run_on("o-3", &id(3), &agent);
        accounts[3].reserve_requester_run(&three).await.unwrap();
        assert!(accounts[3]
            .requester_claim_ready_within(&three, "loop-test", capacity(10))
            .await
            .unwrap());
        // The owner moved to Plus from the administrator's sign-in: 9 at once, so a fourth
        // run is allowed beside the two going.
        assert!(accounts[1]
            .reserve_requester_run(&run_on("o-4", &id(1), &agent))
            .await
            .is_err_and(|error| error.to_string() == OWNER_RUNS_FULL));
        set_tier(&store, &accounts[0], "plus").await;
        accounts[1]
            .reserve_requester_run(&run_on("o-4", &id(1), &agent))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn paid_owners_runs_go_first_and_free_holds_at_most_the_rest_until_its_wait_ends() {
        let (_root, store) = opened().await;
        owner_tiers(&store, json!({}), json!({}));
        set_run_limits(
            &store,
            json!({"max_active_runs_per_agent":100,"plus_reserved_runs":5,"free_max_wait_seconds":3600}),
        );
        let accounts = free_accounts(&store, &["paid", "f1", "f2", "f3", "f4", "f5", "pm"]).await;
        set_tier(&store, &accounts[0], "plus").await;
        let paid_agent = owned_agent(&store, &accounts[0], None, json!({})).await;
        join(&store, &accounts[6..], &paid_agent).await;
        // Five Free runs (the default agent's owner is the administrator, not a paid tier).
        let mut free_runs = Vec::new();
        for (index, account) in accounts[1..6].iter().enumerate() {
            let run = run_on(
                &format!("free-{index}"),
                account.current_user_id(),
                "shared_default",
            );
            account.reserve_requester_run(&run).await.unwrap();
            free_runs.push((account, run));
        }
        let paid = run_on("paid-1", accounts[6].current_user_id(), &paid_agent);
        accounts[6].reserve_requester_run(&paid).await.unwrap();
        // Ceiling 10, one kept for administrators, 5 for paid owners: Free holds at most 4.
        for (account, run) in &free_runs[..4] {
            assert!(account
                .requester_claim_ready_within(run, "loop-test", capacity(10))
                .await
                .unwrap());
        }
        let (fifth, fifth_run) = &free_runs[4];
        assert!(!fifth
            .requester_claim_ready_within(fifth_run, "loop-test", capacity(10))
            .await
            .unwrap());
        // The paid owner's run is not held back. In the scheduler's line it stands at Plus's
        // level, ahead of the Free accounts' runs on the administrator's default agent: anyone
        // but an administrator waits there at Free's level (queue levels).
        assert!(accounts[6]
            .requester_claim_ready_within(&paid, "loop-test", capacity(10))
            .await
            .unwrap());
        let ids = ["free-0", "free-4", "paid-1"];
        let levels = webagent_engine::runtime::scheduler::queue_levels(&store.app_pool, &ids).await;
        assert_eq!((levels["free-0"], levels["paid-1"]), (2, 1));
        // Past its longest wait the Free run is no longer held back.
        sqlx::query("UPDATE requester_run_slots SET first_at=0 WHERE run_id='free-4'")
            .execute(&store.app_pool)
            .await
            .unwrap();
        assert!(fifth
            .requester_claim_ready_within(fifth_run, "loop-test", capacity(10))
            .await
            .unwrap());
    }

    /// QUEUE-LEVELS: each run's level is its agent owner's plan when the slot was taken
    /// (Administrator 0, Plus 1, Free 2, guest-owned 3; on an administrator's agent only an
    /// administrator's own run is 0, anyone else's stands at Free's 2, behind Plus), and a run at
    /// Free's level or below moves up to Plus's level past its longest wait, behind the
    /// administrator's.
    #[tokio::test]
    async fn queue_levels_follow_the_agent_owners_plan_and_a_long_wait_moves_up_to_plus() {
        let (_root, store) = opened().await;
        owner_tiers(&store, json!({}), json!({}));
        set_run_limits(
            &store,
            json!({"max_active_runs_per_agent":100,"free_max_wait_seconds":3600}),
        );
        let mut accounts = free_accounts(&store, &["plus", "free", "member"]).await;
        set_tier(&store, &accounts[0], "plus").await;
        // Only a visitor who is not signed in holds the anonymous tier: a real guest account,
        // which may run only while registration is open.
        let mut policy = store.read_access_policy().unwrap();
        policy["registration"] = json!("open");
        policy["revision"] = json!(policy["revision"].as_u64().unwrap_or(0) + 1);
        store.write_access_policy(&policy).unwrap();
        let guest = store.create_guest_account().await.unwrap();
        let guest = store
            .for_user(guest["user_id"].as_str().unwrap())
            .await
            .unwrap();
        guest
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","status":"active"}),
            )
            .await
            .unwrap();
        accounts.insert(2, guest);
        // Each owner runs their own agent; the member runs the administrator's default agent.
        for (account, rid) in accounts[..3].iter().zip(["plus-1", "free-1", "guest-1"]) {
            let agent = owned_agent(&store, account, None, json!({})).await;
            account
                .reserve_requester_run(&run_on(rid, account.current_user_id(), &agent))
                .await
                .unwrap();
        }
        accounts[3]
            .reserve_requester_run(&run_on(
                "member-1",
                accounts[3].current_user_id(),
                "shared_default",
            ))
            .await
            .unwrap();
        store
            .reserve_requester_run(&run_on(
                "admin-1",
                store.current_user_id(),
                "shared_default",
            ))
            .await
            .unwrap();
        let ids = ["guest-1", "free-1", "member-1", "plus-1", "admin-1"];
        let read = || webagent_engine::runtime::scheduler::queue_levels(&store.app_pool, &ids);
        let levels = read().await;
        assert_eq!(
            ids.map(|id| levels[id]),
            [3, 2, 2, 1, 0],
            "guest-owned, Free, a member on the administrator's agent, Plus, the administrator"
        );
        // Past the longest wait: everyone stands with Plus, the administrator's own run ahead.
        sqlx::query("UPDATE requester_run_slots SET first_at=0")
            .execute(&store.app_pool)
            .await
            .unwrap();
        let levels = read().await;
        assert_eq!(ids.map(|id| levels[id]), [1, 1, 1, 1, 0]);
    }

    #[tokio::test]
    async fn an_owners_daily_compute_is_shared_by_everyone_on_their_agents() {
        let (_root, store) = opened().await;
        owner_tiers(&store, json!({"compute_seconds_per_day":2}), json!({}));
        let accounts = free_accounts(&store, &["owner", "p1", "p2"]).await;
        let agent = owned_agent(&store, &accounts[0], None, json!({})).await;
        join(&store, &accounts[1..], &agent).await;
        let pool = &store.app_pool;
        let day = 20_000;
        use webagent_engine::usage_ledger::{command_refusal_on, record_command_on};
        let p1 = store
            .live_access(accounts[1].current_user_id(), &agent)
            .await
            .unwrap();
        let p2 = store
            .live_access(accounts[2].current_user_id(), &agent)
            .await
            .unwrap();
        assert!(command_refusal_on(pool, &p2, "c2", day)
            .await
            .unwrap()
            .is_none());
        // p1's commands use up the owner's two seconds; p2 is refused on the same agent.
        record_command_on(
            pool,
            &p1.principal.user_id,
            "c1",
            Some(&p1.agent_owner_id),
            day,
            2_000,
        )
        .await
        .unwrap();
        let refused = command_refusal_on(pool, &p2, "c2", day)
            .await
            .unwrap()
            .unwrap();
        assert!(refused.starts_with("Compute limit reached"), "{refused}");
        // Allowed: the next day, the default agent (another owner) and an administrator.
        assert!(command_refusal_on(pool, &p2, "c2", day + 1)
            .await
            .unwrap()
            .is_none());
        let elsewhere = store
            .live_access(accounts[2].current_user_id(), "shared_default")
            .await
            .unwrap();
        assert!(command_refusal_on(pool, &elsewhere, "c3", day)
            .await
            .unwrap()
            .is_none());
        let admin = store
            .live_access(store.current_user_id(), &agent)
            .await
            .unwrap();
        assert!(command_refusal_on(pool, &admin, "c4", day)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn a_persons_own_tier_no_longer_limits_their_runs_on_someone_elses_agent() {
        // User decision 11-23 2:40 PM: the agent's settings and its owner's tier decide.
        let (_root, store) = opened().await;
        owner_tiers(&store, json!({}), json!({"runs_at_once":9}));
        let accounts = free_accounts(&store, &["plus-owner", "free-person"]).await;
        set_tier(&store, &accounts[0], "plus").await;
        let agent = owned_agent(&store, &accounts[0], Some(4), json!({})).await;
        join(&store, &accounts[1..], &agent).await;
        let me = accounts[1].current_user_id().to_owned();
        // Allowed: four runs at once (the member level's 4), past Free's own 2.
        let mut runs = Vec::new();
        for n in 0..4 {
            let run = run_on(&format!("lv-{n}"), &me, &agent);
            accounts[1].reserve_requester_run(&run).await.unwrap();
            runs.push(run);
        }
        assert!(accounts[1]
            .requester_claim_ready_within(&runs[3], "loop-test", capacity(10))
            .await
            .unwrap());
        // Refused: a fifth (the level's limit) and a start with the server's slots full.
        let fifth = accounts[1]
            .reserve_requester_run(&run_on("lv-4", &me, &agent))
            .await
            .unwrap_err();
        assert!(limit_refusal(&fifth));
        going(&store, 9).await;
        assert!(!accounts[1]
            .requester_claim_ready_within(&runs[0], "loop-test", capacity(10))
            .await
            .unwrap());
    }
    /// Single-flight reconcile (admission-lock design G4, test 8): callers arriving together
    /// share passes, at most two for sixteen of them.
    #[tokio::test]
    async fn concurrent_reconciles_share_passes() {
        use std::sync::atomic::Ordering::SeqCst;
        let (_root, one, _two, _actor) = setup().await;
        let flight = reconcile_flight(&one.root);
        let before = flight.started.load(SeqCst);
        let results =
            futures_util::future::join_all((0..16).map(|_| one.reconcile_requester_slots())).await;
        assert!(results.iter().all(Result::is_ok));
        let passes = flight.started.load(SeqCst) - before;
        assert!((1..=2).contains(&passes), "{passes} passes for 16 callers");
    }
    /// A caller never takes the result of a pass that began before it arrived: the run that
    /// finished in between has its slot given back in that caller's own count.
    #[tokio::test]
    async fn a_reconcile_that_began_before_a_caller_arrived_is_not_shared() {
        use std::sync::atomic::Ordering::SeqCst;
        let (_root, one, _two, actor) = setup().await;
        one.reserve_requester_run(&run("first", &actor))
            .await
            .unwrap();
        // Refused while the first run holds the requester's one place.
        let refused = one
            .reserve_requester_run(&run("blocked", &actor))
            .await
            .unwrap_err();
        assert!(limit_refusal(&refused), "{refused}");
        // A pass begins (it holds the lock), then the first run finishes, then a new
        // reservation arrives while that pass is still going.
        let flight = reconcile_flight(&one.root);
        let guard = flight.lock.lock().await;
        let pass = flight.started.fetch_add(1, SeqCst) + 1;
        let mut finished = run("first", &actor);
        finished["status"] = json!("cancelled");
        one.put("run:first", &finished).await.unwrap();
        let second = run("second", &actor);
        let (reserved, ()) = tokio::join!(one.reserve_requester_run(&second), async {
            // The earlier pass ends without having seen the finished run.
            flight.completed.store(pass, SeqCst);
            drop(guard);
        });
        reserved.unwrap();
    }
    // Admission-lock R5: recount only before a refusal, retake check before every count,
    // start-up and periodic passes.
    fn passes(store: &Store) -> u64 {
        reconcile_flight(&store.root)
            .started
            .load(std::sync::atomic::Ordering::SeqCst)
    }
    fn with_status(run: &Value, status: &str) -> Value {
        let mut run = run.clone();
        run["status"] = json!(status);
        run
    }
    async fn released(store: &Store, rid: &str) -> Option<i64> {
        sqlx::query_scalar("SELECT released FROM requester_run_slots WHERE run_id=?")
            .bind(rid)
            .fetch_optional(&store.app_pool)
            .await
            .unwrap()
    }
    /// A run is set aside (paused), then resumed the way the resume route does it (its status
    /// only; no reservation).
    async fn paused_then_resumed(store: &Store, run: &Value) {
        let rid = run["id"].as_str().unwrap();
        store
            .put(&format!("run:{rid}"), &with_status(run, "paused"))
            .await
            .unwrap();
        store.reconcile_requester_slots().await.unwrap();
        assert_eq!(
            released(store, rid).await,
            Some(2),
            "set aside while paused"
        );
        store
            .put(&format!("run:{rid}"), &with_status(run, "queued"))
            .await
            .unwrap();
    }

    /// At the limit, a run resumed since the last pass is counted before a new one: the new
    /// one is refused (after one recount), and the resumed run holds its slot again.
    #[tokio::test]
    async fn a_resumed_run_is_counted_before_a_new_one_at_the_limit() {
        let (_root, one, _two, actor) = setup().await;
        let first = run("first", &actor);
        one.reserve_requester_run(&first).await.unwrap();
        paused_then_resumed(&one, &first).await;
        let before = passes(&one);
        let refused = one
            .reserve_requester_run(&run("second", &actor))
            .await
            .unwrap_err();
        assert!(limit_refusal(&refused), "{refused}");
        assert_eq!(passes(&one), before + 1, "a refusal recounts once");
        assert_eq!(released(&one, "first").await, Some(0));
    }

    /// Below the limit no reservation walks the accounts: a resumed run is taken back by the
    /// check alone, and other reservations run no pass either.
    #[tokio::test]
    async fn below_the_limit_no_reservation_runs_a_full_pass() {
        let (_root, one, two, actor) = setup().await;
        level_runs(&one, "shared_default", 3).await;
        let first = run("first", &actor);
        one.reserve_requester_run(&first).await.unwrap();
        paused_then_resumed(&one, &first).await;
        let before = passes(&one);
        one.reserve_requester_run(&run("second", &actor))
            .await
            .unwrap();
        two.reserve_requester_run(&run("third", two.current_user_id()))
            .await
            .unwrap();
        assert_eq!(passes(&one), before, "no full pass below the limit");
        assert_eq!(
            released(&one, "first").await,
            Some(0),
            "taken back by the check"
        );
    }

    /// A run finished just before is seen on the refusal path: the first count refuses on its
    /// stale slot, the recount frees it, and the reservation is admitted.
    #[tokio::test]
    async fn a_run_finished_just_before_is_seen_before_refusing() {
        let (_root, one, _two, actor) = setup().await;
        let first = run("first", &actor);
        one.reserve_requester_run(&first).await.unwrap();
        one.put("run:first", &with_status(&first, "completed"))
            .await
            .unwrap();
        let before = passes(&one);
        one.reserve_requester_run(&run("second", &actor))
            .await
            .unwrap();
        assert_eq!(passes(&one), before + 1);
    }

    /// Reservations at the limit at once never exceed it, though each refusal recounts.
    #[tokio::test]
    async fn reservations_at_once_at_the_limit_never_exceed_it() {
        let (_root, one, two, actor) = setup().await;
        one.reconcile_requester_slots().await.unwrap();
        let runs: Vec<Value> = (0..4)
            .map(|n| run(&format!("at-once-{n}"), &actor))
            .collect();
        let results = futures_util::future::join_all(runs.iter().enumerate().map(|(n, run)| {
            let store = if n % 2 == 0 { &one } else { &two };
            store.reserve_requester_run(run)
        }))
        .await;
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        let held: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM requester_run_slots WHERE requester_id=? AND released=0",
        )
        .bind(&actor)
        .fetch_one(&one.app_pool)
        .await
        .unwrap();
        assert_eq!(held, 1);
    }

    /// An open run left without any slot row (as after a lost `app.db`) is counted by the
    /// next periodic pass: the pass after it appeared holds a slot for it.
    #[tokio::test]
    async fn the_periodic_pass_counts_a_run_left_without_a_slot() {
        use std::sync::atomic::Ordering::SeqCst;
        let (_root, one, _two, actor) = setup().await;
        let flight = reconcile_flight(&one.root);
        let ticking = one.clone();
        let ticker = tokio::spawn(async move {
            ticking
                .prime_requester_slots(|| std::time::Duration::from_millis(50))
                .await
        });
        let wait_for = |target: u64| {
            let flight = flight.clone();
            async move {
                tokio::time::timeout(std::time::Duration::from_secs(60), async {
                    while flight.completed.load(SeqCst) < target {
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    }
                })
                .await
                .expect("the periodic pass runs");
            }
        };
        wait_for(1).await;
        let orphan = run("orphan", &actor);
        one.put("run:orphan", &orphan).await.unwrap();
        assert_eq!(released(&one, "orphan").await, None);
        let next = flight.started.load(SeqCst) + 1;
        wait_for(next).await;
        ticker.abort();
        assert_eq!(released(&one, "orphan").await, Some(0));
    }

    /// While the start-up pass runs, a reservation waits for it and starts no second pass.
    #[tokio::test]
    async fn a_reservation_during_the_start_up_pass_waits_and_starts_no_second() {
        use std::sync::atomic::Ordering::SeqCst;
        let (_root, one, _two, actor) = setup().await;
        let flight = reconcile_flight(&one.root);
        assert_eq!(flight.started.load(SeqCst), 0);
        let start_up = flight.lock.lock().await;
        let pass = flight.started.fetch_add(1, SeqCst) + 1;
        let first = run("first", &actor);
        let mut reserving = Box::pin(one.reserve_requester_run(&first));
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(20), &mut reserving)
                .await
                .is_err()
        );
        flight.completed.store(pass, SeqCst);
        drop(start_up);
        reserving.await.unwrap();
        assert_eq!(flight.started.load(SeqCst), 1, "no second pass");
    }

    /// A failed run that is resumed takes its given-back slot again: before R5 its claim was
    /// refused ("Requester reservation mismatch") and it was never counted. Counted at once when
    /// the resume route marks it, or at the next pass when it did not.
    #[tokio::test]
    async fn a_resumed_failed_run_is_counted_and_can_start() {
        let (_root, one, _two, actor) = setup().await;
        let first = run("first", &actor);
        let resumed = with_status(&first, "queued");
        one.reserve_requester_run(&first).await.unwrap();
        let fail = || {
            let (one, first, resumed) = (&one, &first, &resumed);
            async move {
                one.put("run:first", &with_status(&first, "failed"))
                    .await
                    .unwrap();
                one.reconcile_requester_slots().await.unwrap();
                assert_eq!(
                    released(&one, "first").await,
                    Some(1),
                    "given back when it failed"
                );
                one.put("run:first", resumed).await.unwrap();
            }
        };
        // Its claim takes the given-back slot again (before R5: "Requester reservation mismatch").
        fail().await;
        one.requester_claim_ready_within(&resumed, "loop-test", capacity(10))
            .await
            .unwrap();
        assert_eq!(released(&one, "first").await, Some(0));
        // Without the resume route's mark (a crash in between) the next pass takes it back.
        fail().await;
        one.reconcile_requester_slots().await.unwrap();
        assert_eq!(released(&one, "first").await, Some(0));
        // With the resume route's retake (R6) it is counted before a new one at the limit.
        fail().await;
        one.retake_requester_slot(&resumed).await.unwrap();
        let refused = one
            .reserve_requester_run(&run("second", &actor))
            .await
            .unwrap_err();
        assert!(limit_refusal(&refused), "{refused}");
        assert_eq!(released(&one, "first").await, Some(0));
    }

    /// Every caller that builds a new run (`prepare_message`, `prepare_followup`) hands it to a
    /// writer that reserves its slot before the run is written (admission, first message,
    /// follow-up entry): reserve-before-create is what keeps runs without a slot out of the
    /// count. A new caller must do the same, then be listed here.
    #[test]
    fn every_new_run_reaches_a_reserving_writer() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut found = std::collections::BTreeSet::new();
        let mut dirs = vec![root.join("src"), root.join("crates")];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
                let name = path.to_string_lossy().into_owned();
                if !name.ends_with(".rs") || name.ends_with("tests.rs") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                // Built so this test's own source does not match.
                let calls = [
                    concat!("prepare_", "message("),
                    concat!("prepare_", "followup("),
                ];
                if text.lines().any(|line| {
                    calls.iter().any(|call| line.contains(call)) && !line.contains("fn prepare_")
                }) {
                    found.insert(
                        path.strip_prefix(root)
                            .unwrap()
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
            }
        }
        let reviewed: std::collections::BTreeSet<String> = [
            "crates/modules/chat/host/api/message_admission.rs",
            "crates/modules/chat/host/followup_queue.rs",
            "crates/modules/chat/host/session_messaging.rs",
            "crates/modules/extensions/host/modules.rs",
            "src/api/direct_messages.rs",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(
            found, reviewed,
            "check each new caller reserves before it writes the run"
        );
    }

    // Admission-lock R6: reserve before reopen.
    /// A retake never refuses, also at the limit: the resumed run holds its slot again beside
    /// the one admitted while it was paused (the designed case), and a reservation after the
    /// retake counts it.
    #[tokio::test]
    async fn a_retake_is_never_refused_and_is_counted_by_the_next_reservation() {
        let (_root, one, _two, actor) = setup().await;
        let first = run("first", &actor);
        one.reserve_requester_run(&first).await.unwrap();
        one.put("run:first", &with_status(&first, "paused"))
            .await
            .unwrap();
        one.reconcile_requester_slots().await.unwrap();
        // Admitted while the first is paused (its slot set aside).
        one.reserve_requester_run(&run("second", &actor))
            .await
            .unwrap();
        // The first resumes at the limit: not refused.
        let resumed = with_status(&first, "queued");
        one.retake_requester_slot(&resumed).await.unwrap();
        assert_eq!(released(&one, "first").await, Some(0));
        one.put("run:first", &resumed).await.unwrap();
        // A reservation after the retake counts it (no pass needed to see it).
        let refused = one
            .reserve_requester_run(&run("third", &actor))
            .await
            .unwrap_err();
        assert!(limit_refusal(&refused), "{refused}");
    }

    /// A retake whose run is then not saved as going (a crash or a failed save between the two)
    /// is undone by the next full pass: the slot is set aside again (paused) or given back
    /// again (failed), even though nothing else in the account changed.
    #[tokio::test]
    async fn a_retake_whose_run_is_not_saved_as_going_is_undone_by_the_next_pass() {
        let (_root, one, _two, actor) = setup().await;
        let first = run("first", &actor);
        one.reserve_requester_run(&first).await.unwrap();
        one.put("run:first", &with_status(&first, "paused"))
            .await
            .unwrap();
        one.reconcile_requester_slots().await.unwrap();
        assert_eq!(released(&one, "first").await, Some(2));
        one.retake_requester_slot(&with_status(&first, "queued"))
            .await
            .unwrap();
        assert_eq!(released(&one, "first").await, Some(0));
        one.reconcile_requester_slots().await.unwrap();
        assert_eq!(released(&one, "first").await, Some(2), "set aside again");
        one.put("run:first", &with_status(&first, "failed"))
            .await
            .unwrap();
        one.reconcile_requester_slots().await.unwrap();
        assert_eq!(released(&one, "first").await, Some(1));
        one.retake_requester_slot(&with_status(&first, "queued"))
            .await
            .unwrap();
        one.reconcile_requester_slots().await.unwrap();
        assert_eq!(released(&one, "first").await, Some(1), "given back again");
    }
}
