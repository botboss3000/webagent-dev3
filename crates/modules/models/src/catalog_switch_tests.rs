//! The agent owner's catalog switch at every new model call, pin, choice and saved roster:
//! what it refuses, and the models and owners it leaves alone.
use crate::{
    account_catalog::{Adoption, Origin, PlatformPin, Preferences, Source},
    catalog_switch::{
        closed, label, offered, offers_credit, payer_reader, refusal_text, refused_text, text,
        CatalogBlocked, CatalogReason, Reader, Stage, OWNER_TEXT, READER_TEXT,
    },
    model_selection::{
        AgentModels, Catalog, FailoverState, FailureKind, ModelRole, RoleAssignment, SelectionPlan,
        Transport,
    },
    platform_catalog::{Entry, Mutation},
    provider::{Provider, ProviderFailure, ProviderSelection},
    runtime::{Runtime, SessionAuthority},
    storage::{
        fixtures::{byo_catalog, Fixture, Storage},
        RuntimeStorage,
    },
};
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock};
use tokio_util::sync::CancellationToken;

const AGENT: &str = "alice-agent";
const CLOUD: &str = "platform:cloud";
const JUDGE: &str = "platform:judge";
const LAYA: &str = "platform:laya";
const OWN: &str = "model";

struct Access<'a>(&'a Fixture);
impl SessionAuthority for Access<'_> {
    fn live_access<'a>(
        &'a self,
        user: &'a str,
        _session: &'a str,
        agent: &'a str,
    ) -> impl Future<Output = Result<webagent_access::authority::LiveAccess>> + Send + 'a {
        async move { self.0.repo().live_access(user, agent).await }
    }
}

/// What a runtime borrows; building it again over the same storage is a restart.
struct Process {
    provider: Provider,
    gate: Arc<webagent_gate::Gate>,
    refresh: Arc<Mutex<()>>,
    login: Arc<RwLock<Option<Value>>>,
    stop: CancellationToken,
}
impl Process {
    fn start() -> Self {
        Self {
            provider: Provider::new(),
            gate: Arc::new(webagent_gate::Gate::new()),
            refresh: Arc::new(Mutex::new(())),
            login: Arc::new(RwLock::new(None)),
            stop: CancellationToken::new(),
        }
    }
    fn runtime<'a>(&'a self, f: &'a Fixture, user: &'a str) -> Runtime<'a, Storage> {
        Runtime::new(
            f.repo_as(user),
            &self.provider,
            &self.gate,
            &self.refresh,
            &self.login,
            &self.stop,
        )
    }
}

fn entry(id: &str, transport: Transport, capability: &str) -> Entry {
    Entry {
        id: id.into(),
        display_name: id.into(),
        upstream_model: format!("{id}-model"),
        transport,
        capabilities: BTreeSet::from([capability.to_owned()]),
        bridge_client: None,
        bridge_route: None,
        compaction: Default::default(),
        effort: None,
        backups: Vec::new(),
        auto_resume_on_usage_reset: false,
        administrators_only: false,
    }
}

fn source(id: &str) -> Source {
    Source {
        origin: Origin::Platform,
        entry_id: id.into(),
    }
}

async fn adopt(f: &Fixture, user: &str, agent: &str, id: &str) -> Result<Value> {
    let repo = f.repo_as(user);
    let revision = repo
        .agent_model_catalog(agent)
        .await?
        .agent_models
        .get(agent)
        .map_or(0, |roster| roster.revision);
    let input = Adoption {
        client_request_id: format!("adopt-{id}-{revision}"),
        expected_roster_revision: revision,
        source: source(id),
        alias: id.into(),
    };
    repo.adopt_byo_source(user, agent, &input).await
}

async fn switch(f: &Fixture, allowed: bool) {
    f.repo()
        .access()
        .set_catalog_models("alice", Some(allowed))
        .await
        .unwrap();
}

/// Published models "cloud" (text), "judge" (decision) and the self-hosted "laya" (decision),
/// and Alice's agent with all three and her own connected "model". Admin chats on it as a
/// member.
async fn fixture() -> Fixture {
    let f = Fixture::new().await;
    f.add_agent(AGENT, "alice").await;
    let member = json!({"user_id":"admin","agent_id":AGENT,"relationship":"member",
        "agent_administrator":false,"revision":1});
    sqlx::query("INSERT INTO agent_memberships VALUES('admin',?,?)")
        .bind(AGENT)
        .bind(webagent_access::storage::RecordCodec::seal(&f.storage, &member).unwrap())
        .execute(&f.storage.agent)
        .await
        .unwrap();
    let repo = f.repo();
    let entries = [
        entry("cloud", Transport::DEEPSEEK, "text"),
        entry("judge", Transport::Typesafe, "decision"),
        Entry {
            upstream_model: "laya".into(),
            ..entry("laya", Transport::Local, "decision")
        },
    ];
    let entries: BTreeMap<String, Entry> = entries.map(|e| (e.id.clone(), e)).into();
    repo.mutate_platform_roster(0, Mutation::Draft { entries }, "admin")
        .await
        .unwrap();
    for (revision, id) in [(1, "cloud"), (2, "judge")] {
        let key = concat!("synthetic-", "catalog-key");
        repo.platform_credential_set(id, revision, Some(key), "admin")
            .await
            .unwrap();
    }
    repo.mutate_platform_roster(3, Mutation::Publish { rollback: None }, "admin")
        .await
        .unwrap();
    let mut catalog = byo_catalog();
    for connection in catalog.connections.values_mut() {
        connection.allowed_agents.insert(AGENT.into());
    }
    for entry in catalog.entries.values_mut() {
        entry.allowed_agents.insert(AGENT.into());
    }
    f.repo_as("alice")
        .save_model_catalog(&catalog, 0)
        .await
        .unwrap();
    f.storage
        .user_models("alice")
        .await
        .unwrap()
        .put(
            "provider_credential:synthetic",
            &json!({"api_key":concat!("synthetic-","own-key")}),
        )
        .await
        .unwrap();
    for id in [CLOUD, JUDGE, LAYA] {
        adopt(&f, "alice", AGENT, id).await.unwrap();
    }
    roster(&f, |roster| {
        roster.entry_ids.push(OWN.into());
        roster
            .roles
            .insert(ModelRole::Standard, RoleAssignment::new(CLOUD));
    })
    .await;
    f
}

async fn roster(f: &Fixture, change: impl FnOnce(&mut AgentModels)) -> Catalog {
    let repo = f.repo_as("alice");
    let mut catalog = repo.agent_model_catalog(AGENT).await.unwrap();
    change(catalog.agent_models.get_mut(AGENT).unwrap());
    repo.save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap()
}

/// Publishes the catalog again after `change`.
async fn republish(f: &Fixture, change: impl FnOnce(&mut BTreeMap<String, Entry>)) {
    let repo = f.repo();
    let roster = repo.platform_roster().await.unwrap().unwrap();
    let mut entries = roster.draft;
    change(&mut entries);
    for (after, operation) in [
        Mutation::Draft { entries },
        Mutation::Publish { rollback: None },
    ]
    .into_iter()
    .enumerate()
    {
        let revision = roster.revision + after as u64;
        repo.mutate_platform_roster(revision, operation, "admin")
            .await
            .unwrap();
    }
}

fn only_administrators(id: &str) -> impl FnOnce(&mut BTreeMap<String, Entry>) + '_ {
    move |entries| entries.get_mut(id).unwrap().administrators_only = true
}

/// `role`'s plan as saved, before the switch is asked, as a run holds it.
fn run(catalog: &Catalog, entry: &str, role: ModelRole, user: &str) -> (ProviderSelection, Value) {
    let mut plan = catalog.resolve_custom(AGENT, OWN).unwrap();
    if role != ModelRole::Standard || entry != OWN {
        let mut catalog = catalog.clone();
        catalog
            .agent_models
            .get_mut(AGENT)
            .unwrap()
            .roles
            .insert(role, RoleAssignment::new(entry));
        plan = catalog.resolve_role(AGENT, role).unwrap();
    }
    let selection = ProviderSelection {
        provider: plan.candidates[0].transport.provider_id(),
        model: plan.candidates[0].upstream_model.clone(),
    };
    let run = json!({"agent_id":AGENT,"session_id":"chat","requester_user_id":user,
        "selection_plan":plan,"failover_state":FailoverState::default()});
    (selection, run)
}

fn entries(plan: &SelectionPlan) -> Vec<&str> {
    plan.candidates
        .iter()
        .map(|c| c.entry_id.as_str())
        .collect()
}

/// Turned off under a queued or running run, the switch refuses its next call with the text for
/// who reads it, sends nothing, and still authorizes the run itself (its tools, approvals and
/// recovery), before and after a restart. The owner's own model and a local one go on.
#[tokio::test]
async fn a_new_call_is_refused_while_the_run_stays_authorized() {
    let f = fixture().await;
    let access = Access(&f);
    let catalog = f.repo().agent_model_catalog(AGENT).await.unwrap();
    let (cloud, owners) = run(&catalog, CLOUD, ModelRole::Standard, "alice");
    let (_, members) = run(&catalog, CLOUD, ModelRole::Standard, "admin");
    let process = Process::start();
    let runtime = process.runtime(&f, "alice");
    let served = runtime.tokens_for(&cloud, &owners, &access).await.unwrap();
    assert_eq!(served["api_key"], concat!("synthetic-", "catalog-key"));

    switch(&f, false).await;
    for restarted in [false, true] {
        let process = Process::start();
        let runtime = process.runtime(&f, "alice");
        for (run, owner, text) in [(&owners, true, OWNER_TEXT), (&members, false, READER_TEXT)] {
            let run: Value = serde_json::from_str(&run.to_string()).unwrap();
            let error = runtime.tokens_for(&cloud, &run, &access).await.unwrap_err();
            assert_eq!(
                CatalogBlocked::in_error(&error),
                Some(&CatalogBlocked {
                    owner,
                    reason: CatalogReason::NotIncluded,
                    payer: "alice".into(),
                    above_free: !owner,
                }),
                "restarted: {restarted}"
            );
            assert_eq!(error.to_string(), READER_TEXT);
            let repo = f.repo();
            assert_eq!(refused_text(&repo.access(), &error).await, Some(text));
            let failure = error.downcast_ref::<ProviderFailure>().unwrap();
            assert_eq!(failure.kind, FailureKind::ModelUnavailable);
            assert!(!failure.response_started && !failure.offline);
            let candidate = runtime.run_candidate(&run, &access).await.unwrap().unwrap();
            assert_eq!(candidate.entry_id, CLOUD);
        }
        let (own, run_on_own) = run(&catalog, OWN, ModelRole::Standard, "admin");
        let tokens = runtime.tokens_for(&own, &run_on_own, &access).await;
        assert_eq!(tokens.unwrap()["api_key"], concat!("synthetic-", "own-key"));
        let (local, run_on_local) = run(&catalog, LAYA, ModelRole::Decision, "alice");
        let tokens = runtime.tokens_for(&local, &run_on_local, &access).await;
        assert_eq!(tokens.unwrap(), json!({}));
        let (judge, run_on_judge) = run(&catalog, JUDGE, ModelRole::Decision, "alice");
        let refused = runtime.tokens_for(&judge, &run_on_judge, &access).await;
        assert!(CatalogBlocked::in_error(&refused.unwrap_err()).is_some());
    }

    switch(&f, true).await;
    assert!(runtime.tokens_for(&cloud, &owners, &access).await.is_ok());
}

/// An administrator's own agent always runs on catalog models, for every caller.
#[tokio::test]
async fn an_administrators_agent_is_never_switched_off() {
    let f = fixture().await;
    let repo = f.repo();
    let access = repo.access();
    assert!(access
        .set_catalog_models("admin", Some(false))
        .await
        .is_err());
    adopt(&f, "admin", "shared_default", CLOUD).await.unwrap();
    // The switch of the person chatting is not the owner's.
    switch(&f, false).await;
    let pin = pin(&f, "shared_default", CLOUD).await;
    for user in ["admin", "alice"] {
        assert!(f
            .repo_as(user)
            .platform_dispatch_tokens(user, "shared_default", &pin)
            .await
            .is_ok());
    }
}

async fn pin(f: &Fixture, agent: &str, id: &str) -> PlatformPin {
    let catalog = f.repo().agent_model_catalog(agent).await.unwrap();
    catalog.platform_sources[id].clone()
}

/// The decision tool's own credential path asks the same switch.
#[tokio::test]
async fn the_decision_tool_path_is_refused_for_catalog_models_only() {
    let f = fixture().await;
    let (judge, laya) = (pin(&f, AGENT, JUDGE).await, pin(&f, AGENT, LAYA).await);
    let repo = f.repo_as("alice");
    assert!(repo
        .platform_dispatch_tokens("alice", AGENT, &judge)
        .await
        .is_ok());
    switch(&f, false).await;
    let error = repo
        .platform_dispatch_tokens("alice", AGENT, &judge)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), READER_TEXT);
    let tokens = repo.platform_dispatch_tokens("alice", AGENT, &laya).await;
    assert_eq!(tokens.unwrap(), json!({}));
}

/// A new plan leaves catalog models out: the next allowed backup, else the role's defaults, else
/// any own model on the agent's list, else the refusal. The saved roster keeps its order.
#[tokio::test]
async fn a_new_plan_uses_the_next_allowed_model_and_keeps_the_saved_order() {
    let f = fixture().await;
    let access = Access(&f);
    let process = Process::start();
    let runtime = process.runtime(&f, "alice");
    let plan = |catalog: &Catalog, role| {
        let mut plan = catalog.resolve_role(AGENT, role).unwrap();
        let (runtime, access) = (&runtime, &access);
        async move {
            let pinned = runtime
                .pin_model_plan(&mut plan, "alice", Some("chat"), access)
                .await;
            pinned.map(|()| plan)
        }
    };
    let slots = [
        ModelRole::Standard,
        ModelRole::SessionNaming,
        ModelRole::Helper,
        ModelRole::Compaction,
        ModelRole::Manager,
    ];
    // No own text model on the agent's list: refused, whichever text slot asks.
    let catalog = roster(&f, |roster| roster.entry_ids.retain(|id| id != OWN)).await;
    assert_eq!(
        entries(&plan(&catalog, ModelRole::Standard).await.unwrap()),
        [CLOUD]
    );
    switch(&f, false).await;
    for role in slots {
        let error = plan(&catalog, role).await.unwrap_err();
        assert_eq!(
            CatalogBlocked::in_error(&error).unwrap().text(),
            OWNER_TEXT,
            "{role:?}"
        );
    }
    // Her own model on the list answers every text slot before she appoints it anywhere, and a
    // chat that picked the catalog one.
    let catalog = roster(&f, |roster| roster.entry_ids.push(OWN.into())).await;
    for role in slots {
        let pinned = plan(&catalog, role).await.unwrap();
        assert_eq!((pinned.role, entries(&pinned)), (role, vec![OWN]));
        // The job still has it for a message review waiting on it, until it leaves the list.
        assert!(catalog.resolve_role(AGENT, role).unwrap().offers(OWN));
    }
    let mut without = catalog.clone();
    let models = without.agent_models.get_mut(AGENT).unwrap();
    models.entry_ids.retain(|id| id != OWN);
    let left = without.resolve_role(AGENT, ModelRole::Manager).unwrap();
    assert!(left.offers(CLOUD) && !left.offers(OWN));
    let mut picked = catalog.resolve_custom(AGENT, CLOUD).unwrap();
    runtime
        .pin_model_plan(&mut picked, "alice", Some("chat"), &access)
        .await
        .unwrap();
    assert_eq!(entries(&picked), [OWN]);
    assert_eq!(picked.custom_entry_id.as_deref(), Some(CLOUD));
    // Her own model behind the catalog one.
    let catalog = roster(&f, |roster| {
        roster.aliases.insert(CLOUD.into(), vec![OWN.into()]);
        roster
            .roles
            .insert(ModelRole::Compaction, RoleAssignment::new(CLOUD));
    })
    .await;
    assert_eq!(
        entries(&catalog.resolve(AGENT).unwrap()),
        [CLOUD, OWN],
        "the saved order"
    );
    let pinned = plan(&catalog, ModelRole::Standard).await.unwrap();
    assert_eq!(entries(&pinned), [OWN]);
    let stored = f.repo().agent_model_catalog(AGENT).await.unwrap();
    assert_eq!(entries(&stored.resolve(AGENT).unwrap()), [CLOUD, OWN]);
    // A slot whose own model is refused takes its defaults: the System default for text, the
    // local Decision default for decisions.
    let catalog = roster(&f, |roster| {
        roster.aliases.clear();
        for (role, id) in [
            (ModelRole::SystemDefault, OWN),
            (ModelRole::Decision, JUDGE),
            (ModelRole::DecisionDefault, LAYA),
        ] {
            roster.roles.insert(role, RoleAssignment::new(id));
        }
    })
    .await;
    for (role, id) in [
        (ModelRole::Compaction, OWN),
        (ModelRole::RunStatus, OWN),
        (ModelRole::Decision, LAYA),
    ] {
        let pinned = plan(&catalog, role).await.unwrap();
        assert_eq!((pinned.role, entries(&pinned)), (role, vec![id]));
    }
    assert_eq!(
        entries(&plan(&catalog, ModelRole::Standard).await.unwrap()),
        [OWN]
    );
    switch(&f, true).await;
    assert_eq!(
        entries(&plan(&catalog, ModelRole::Decision).await.unwrap()),
        [JUDGE]
    );
}

/// An own model whose key was deleted, or whose sign-in was never finished, is passed over for
/// the next one, on the list and as a backup. With no other one the plan is refused.
#[tokio::test]
async fn an_own_model_without_a_saved_key_does_not_answer_for_a_refused_one() {
    let f = fixture().await;
    let access = Access(&f);
    let process = Process::start();
    let runtime = process.runtime(&f, "alice");
    let repo = f.repo_as("alice");
    let mut catalog = repo.agent_model_catalog(AGENT).await.unwrap();
    let mut entry = catalog.entries[OWN].clone();
    let mut connection = catalog.connections[&entry.connection_id].clone();
    connection.id = "keyless".into();
    connection.credential_ref = "provider_credential:keyless".into();
    entry.id = "keyless".into();
    entry.connection_id = "keyless".into();
    catalog.connections.insert("keyless".into(), connection);
    catalog.entries.insert("keyless".into(), entry);
    repo.save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    switch(&f, false).await;
    let own = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
    for (listed, backups, expected) in [
        (own(&["keyless", OWN]), own(&[]), Some(OWN)),
        (own(&["keyless", OWN]), own(&["keyless", OWN]), Some(OWN)),
        (own(&["keyless"]), own(&["keyless"]), None),
    ] {
        let catalog = roster(&f, |roster| {
            roster
                .entry_ids
                .retain(|id| ![OWN, "keyless"].contains(&id.as_str()));
            roster.entry_ids.extend(listed);
            roster.aliases.clear();
            if !backups.is_empty() {
                roster.aliases.insert(CLOUD.into(), backups);
            }
        })
        .await;
        let mut plan = catalog.resolve(AGENT).unwrap();
        let pinned = runtime
            .pin_model_plan(&mut plan, "alice", Some("chat"), &access)
            .await;
        match expected {
            Some(id) => {
                pinned.unwrap();
                assert_eq!(entries(&plan), [id]);
            }
            None => assert_eq!(pinned.unwrap_err().to_string(), READER_TEXT),
        }
    }
}

/// A step that asks one model once pins only that one, and its backups stand in for it only
/// while the switch refuses it.
#[tokio::test]
async fn a_single_model_step_reaches_its_backups_only_when_refused() {
    let f = fixture().await;
    let access = Access(&f);
    let process = Process::start();
    let runtime = process.runtime(&f, "alice");
    let catalog = roster(&f, |roster| {
        roster.aliases.insert(JUDGE.into(), vec![LAYA.into()]);
        roster
            .roles
            .insert(ModelRole::Decision, RoleAssignment::new(JUDGE));
    })
    .await;
    for (allowed, expected) in [(true, JUDGE), (false, LAYA)] {
        switch(&f, allowed).await;
        let mut plan = catalog.resolve_role(AGENT, ModelRole::Decision).unwrap();
        assert_eq!(entries(&plan), [JUDGE, LAYA]);
        plan.keep_first();
        assert_eq!(entries(&plan), [JUDGE], "nothing else is pinned");
        runtime
            .pin_model_plan(&mut plan, "alice", Some("chat"), &access)
            .await
            .unwrap();
        assert_eq!(entries(&plan), [expected]);
    }
}

/// With the switch off the critical tool guard still finds a model: the agent's own text model
/// behind the refused Decision model and the refused System default.
#[tokio::test]
async fn the_guard_reaches_the_agents_own_text_model() {
    let f = fixture().await;
    let access = Access(&f);
    let process = Process::start();
    let runtime = process.runtime(&f, "alice");
    let catalog = roster(&f, |roster| {
        roster.aliases.insert(CLOUD.into(), vec![OWN.into()]);
        for (role, id) in [
            (ModelRole::SystemDefault, CLOUD),
            (ModelRole::Decision, JUDGE),
        ] {
            roster.roles.insert(role, RoleAssignment::new(id));
        }
    })
    .await;
    for (allowed, expected) in [(true, vec![JUDGE, CLOUD, OWN]), (false, vec![OWN])] {
        switch(&f, allowed).await;
        let mut asked = Vec::new();
        for mut plan in catalog.resolve_guard(AGENT).unwrap() {
            let pinned = runtime
                .pin_model_plan(&mut plan, "alice", Some("chat"), &access)
                .await;
            match pinned {
                Ok(()) => asked.push(plan.candidates[0].entry_id.clone()),
                Err(error) => assert!(CatalogBlocked::in_error(&error).is_some()),
            }
        }
        assert_eq!(asked, expected);
    }
}

/// An account without catalog models is offered only the local ones; a new catalog choice is
/// refused with the reason, and what was chosen before stays saved.
#[tokio::test]
async fn catalog_models_are_offered_and_chosen_only_with_the_switch_on() {
    let f = fixture().await;
    let repo = f.repo_as("alice");
    let offered = || async {
        let choices = repo.account_model_choices("alice").await.unwrap();
        choices["available_platform_models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|model| model["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(offered().await, [CLOUD, JUDGE, LAYA]);
    let saved = repo.account_model_preferences("alice").await.unwrap();
    assert!(saved.selected_platform_ids.contains(CLOUD));
    switch(&f, false).await;
    assert_eq!(offered().await, [LAYA]);
    // Kept: an unrelated change to preferences that already hold catalog models.
    let mut own_default = saved.clone();
    own_default.default_entry_id = Some("byo:model".into());
    let saved = repo
        .save_account_model_preferences("alice", &own_default)
        .await
        .unwrap();
    assert!(saved.selected_platform_ids.contains(CLOUD));
    let cloud_default = Preferences {
        default_entry_id: Some(CLOUD.into()),
        ..saved.clone()
    };
    let error = repo
        .save_account_model_preferences("alice", &cloud_default)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), OWNER_TEXT);
    // Adding one to another of her agents.
    f.add_agent("second", "alice").await;
    let error = adopt(&f, "alice", "second", CLOUD).await.unwrap_err();
    assert_eq!(error.to_string(), OWNER_TEXT);
    adopt(&f, "alice", "second", LAYA).await.unwrap();
    // A new agent does not start on a catalog default chosen earlier.
    switch(&f, true).await;
    repo.save_account_model_preferences("alice", &cloud_default)
        .await
        .unwrap();
    switch(&f, false).await;
    f.add_agent("third", "alice").await;
    assert!(!repo.seed_new_agent_default("alice", "third").await.unwrap());
    switch(&f, true).await;
    assert!(repo.seed_new_agent_default("alice", "third").await.unwrap());
}

/// What the owner's pages show of catalog models they cannot use: billing's refusal names them with
/// what would open them, a plan without them does not, and nobody but the payer reads why.
#[tokio::test]
async fn locked_catalog_models_are_named_only_when_a_plan_or_credit_opens_them() {
    use crate::api::selection::response;
    let f = fixture().await;
    let repo = f.repo_as("alice");
    let process = Process::start();
    let runtime = process.runtime(&f, "alice");
    let shown = |user: &'static str| {
        let (f, repo, runtime) = (&f, &repo, &runtime);
        async move {
            let choices = repo.account_model_choices("alice").await.unwrap();
            let locked: Vec<Value> = choices["locked_platform_models"]
                .as_array()
                .unwrap()
                .iter()
                .map(|model| model["id"].clone())
                .collect();
            let catalog = f.repo().agent_model_catalog(AGENT).await.unwrap();
            let page = response(runtime, &json!({"_user_id":user}), AGENT, &catalog).await;
            let label = page.unwrap().0["catalog_label"].clone();
            (locked, choices["locked_label"].clone(), label)
        }
    };
    let none = (Vec::new(), Value::Null, Value::Null);
    assert_eq!(shown("alice").await, none);
    switch(&f, false).await;
    let plan = (Vec::new(), Value::Null, json!("Not in your plan"));
    assert_eq!(shown("alice").await, plan);
    f.repo()
        .access()
        .set_catalog_models("alice", None)
        .await
        .unwrap();
    sqlx::raw_sql(
        "UPDATE billing_link SET switched_on=1,first_connected_at=1,state='charging';
        INSERT INTO billing_catalog_access VALUES('alice',0,'no_balance',1);",
    )
    .execute(&f.storage.app)
    .await
    .unwrap();
    let (locked, choice, page) = shown("alice").await;
    assert_eq!(locked, [CLOUD, JUDGE]);
    assert_eq!(choice, page);
    let given_plus = matches!(
        payer_reader(&f.repo().access(), "alice").await.unwrap(),
        Reader::Payer {
            given_plus: true,
            ..
        }
    );
    let words = ["Needs Plus or credit", "Needs credit"];
    assert_eq!(page, words[usize::from(given_plus)]);
    // Somebody else on the same agent.
    assert_eq!(shown("admin").await.2, Value::Null);
    // No plan or credit opens a model for administrators only, so it is not among them.
    republish(&f, only_administrators("cloud")).await;
    assert_eq!(
        shown("alice").await,
        (vec![json!(JUDGE)], page.clone(), page)
    );
    let catalog = f.repo().agent_model_catalog(AGENT).await.unwrap();
    let response = response(&runtime, &json!({"_user_id":"alice"}), AGENT, &catalog).await;
    let health = response.unwrap().0["health"].clone();
    assert_eq!(health[CLOUD]["reason"], "administrators_only");
    assert_eq!(health[JUDGE]["reason"], "catalog_credit");
    for reason in REASONS {
        assert_eq!(label(reason, Reader::Other), None);
        let reader = |given_plus| Reader::Payer {
            can_buy: true,
            given_plus,
        };
        let sold = matches!(reason, CatalogReason::NoBalance | CatalogReason::UsedUp);
        assert_eq!(label(reason, reader(false)) == Some(words[0]), sold);
        assert_eq!(label(reason, reader(true)) == Some(words[1]), sold);
    }
}

/// The Model page: no blocked catalog model is available or newly appointed, while a save that
/// leaves the old appointments alone goes through.
#[tokio::test]
async fn a_saved_roster_takes_no_new_catalog_model_while_the_switch_is_off() {
    use crate::api::selection::{manager_view, response, save_catalog};
    let f = fixture().await;
    let process = Process::start();
    let runtime = process.runtime(&f, "alice");
    let alice = json!({"_user_id":"alice"});
    let available = || async {
        let catalog = f.repo().agent_model_catalog(AGENT).await.unwrap();
        let page = response(&runtime, &alice, AGENT, &catalog).await.unwrap();
        page.0["available_entries"].clone()
    };
    assert_eq!(available().await, json!([OWN, CLOUD, JUDGE, LAYA]));
    switch(&f, false).await;
    assert_eq!(available().await, json!([OWN, LAYA]));
    let appoint = |change: fn(&mut AgentModels)| {
        let (runtime, alice) = (&runtime, &alice);
        async move {
            let mut view = manager_view(runtime, alice, AGENT).await.unwrap();
            change(view.agent_models.get_mut(AGENT).unwrap());
            save_catalog(runtime, alice, AGENT, view, &BTreeSet::new()).await
        }
    };
    let refused: [fn(&mut AgentModels); 3] = [
        |r| {
            r.roles
                .insert(ModelRole::Helper, RoleAssignment::new(CLOUD));
        },
        |r| {
            r.mode_models.insert("plan".into(), CLOUD.into());
        },
        |r| {
            r.aliases.insert(OWN.into(), vec![CLOUD.into()]);
        },
    ];
    for change in refused {
        let error = appoint(change).await.unwrap_err();
        assert!(format!("{error:?}").contains(OWNER_TEXT), "{error:?}");
    }
    let saved = appoint(|r| {
        r.roles.insert(ModelRole::Helper, RoleAssignment::new(OWN));
        r.roles
            .insert(ModelRole::Decision, RoleAssignment::new(LAYA));
    })
    .await
    .unwrap();
    let roles = &saved.agent_models[AGENT].roles;
    assert_eq!(roles[&ModelRole::Standard].entry_id, CLOUD);
    assert_eq!(roles[&ModelRole::Helper].entry_id, OWN);
}

/// On the built-in Designer the person it works for pays. While billing charges nobody nothing
/// changes there; once it does, a member's call never reaches a model its owner connected, neither
/// as the first choice, nor as a backup, nor from a plan pinned before. Administrators keep it.
#[tokio::test]
async fn a_member_never_reaches_the_designer_owners_own_model_once_billing_charges() {
    const DESIGNER: &str = webagent_configuration::designer::AGENT;
    let f = fixture().await;
    f.add_agent(DESIGNER, "admin").await;
    for (user, relationship) in [("admin", "owner"), ("alice", "member")] {
        let member = json!({"user_id":user,"agent_id":DESIGNER,"relationship":relationship,
            "agent_administrator":false,"revision":1});
        sqlx::query("INSERT OR REPLACE INTO agent_memberships VALUES(?,?,?)")
            .bind(user)
            .bind(DESIGNER)
            .bind(webagent_access::storage::RecordCodec::seal(&f.storage, &member).unwrap())
            .execute(&f.storage.agent)
            .await
            .unwrap();
    }
    let admin = f.repo_as("admin");
    let mut catalog = byo_catalog();
    catalog.owner_id = "admin".into();
    for connection in catalog.connections.values_mut() {
        connection.owner_id = "admin".into();
        connection.allowed_agents.insert(DESIGNER.into());
    }
    for entry in catalog.entries.values_mut() {
        entry.owner_id = "admin".into();
        entry.allowed_agents.insert(DESIGNER.into());
    }
    admin.save_model_catalog(&catalog, 0).await.unwrap();
    f.storage
        .user_models("admin")
        .await
        .unwrap()
        .put(
            "provider_credential:synthetic",
            &json!({"api_key":concat!("synthetic-","own-key")}),
        )
        .await
        .unwrap();
    adopt(&f, "admin", DESIGNER, CLOUD).await.unwrap();
    let mut catalog = admin.agent_model_catalog(DESIGNER).await.unwrap();
    let models = catalog.agent_models.get_mut(DESIGNER).unwrap();
    models.entry_ids.push(OWN.into());
    models.aliases.insert(CLOUD.into(), vec![OWN.into()]);
    models
        .roles
        .insert(ModelRole::Standard, RoleAssignment::new(CLOUD));
    admin
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    let catalog = admin.agent_model_catalog(DESIGNER).await.unwrap();

    let access = Access(&f);
    let process = Process::start();
    let runtime = process.runtime(&f, "alice");
    let pinned = |entry: &'static str, user: &'static str| {
        let mut plan = catalog.resolve_custom(DESIGNER, entry).unwrap();
        let (runtime, access) = (&runtime, &access);
        async move {
            let pinned = runtime
                .pin_model_plan(&mut plan, user, Some("chat"), access)
                .await;
            pinned.map(|()| plan)
        }
    };
    let call = |plan: &SelectionPlan, index: usize, user: &str| {
        let candidate = &plan.candidates[index];
        let selection = ProviderSelection {
            provider: candidate.transport.provider_id(),
            model: candidate.upstream_model.clone(),
        };
        let state = FailoverState {
            candidate_index: index,
            ..FailoverState::default()
        };
        let run = json!({"agent_id":DESIGNER,"session_id":"chat","requester_user_id":user,
            "selection_plan":plan,"failover_state":state});
        let (runtime, access) = (&runtime, &access);
        async move { runtime.tokens_for(&selection, &run, access).await }
    };

    // A catalog call is recorded for whoever pays, who here is the member and not the owner.
    let recorded = |tokens: &Value| {
        let facts = &tokens[crate::transport::meter::FACTS];
        (
            facts["owner"].clone(),
            facts["requester"].clone(),
            facts["billable"].clone(),
        )
    };
    // Billing charges nobody: the owner's own model answers a member, first or as the backup.
    let before = pinned(CLOUD, "alice").await.unwrap();
    assert_eq!(entries(&before), [CLOUD, OWN]);
    for index in [0, 1] {
        let tokens = call(&before, index, "alice").await.unwrap();
        let expected = (json!("alice"), json!("alice"), json!(false));
        assert!(index == 1 || recorded(&tokens) == expected);
    }
    let own_before = pinned(OWN, "alice").await.unwrap();

    sqlx::raw_sql(
        "UPDATE billing_link SET switched_on=1,first_connected_at=1,state='charging';
        INSERT INTO billing_catalog_access VALUES('alice',1,'none',1);",
    )
    .execute(&f.storage.app)
    .await
    .unwrap();
    // Her balance pays the catalog model. The backup is refused, also in the plan pinned before.
    assert_eq!(entries(&pinned(CLOUD, "alice").await.unwrap()), [CLOUD]);
    assert_eq!(
        recorded(&call(&before, 0, "alice").await.unwrap()),
        (json!("alice"), json!("alice"), json!(true))
    );
    assert_eq!(
        recorded(&call(&before, 0, "admin").await.unwrap()).0,
        "admin"
    );
    let error = call(&before, 1, "alice").await.unwrap_err();
    // She pays, and no credit opens a model its owner connected, so nothing waits for one.
    let blocked = CatalogBlocked::in_error(&error).unwrap();
    assert_eq!(
        (blocked.owner, blocked.reason, blocked.payer.as_str()),
        (true, CatalogReason::AdminsOnly, "alice")
    );
    assert!(call(&own_before, 0, "alice").await.is_err());
    // An administrator keeps both.
    assert_eq!(
        entries(&pinned(CLOUD, "admin").await.unwrap()),
        [CLOUD, OWN]
    );
    assert!(call(&before, 1, "admin").await.is_ok());

    // Used up: her own switch refuses the catalog model, and nothing stands in for it.
    sqlx::query("UPDATE billing_catalog_access SET allowed=0,reason='used_up'")
        .execute(&f.storage.app)
        .await
        .unwrap();
    assert!(call(&before, 0, "alice").await.is_err());
    let error = pinned(CLOUD, "alice").await.unwrap_err();
    let blocked = CatalogBlocked::in_error(&error).unwrap();
    assert_eq!(
        (blocked.owner, blocked.reason),
        (true, CatalogReason::UsedUp)
    );
    assert!(call(&before, 0, "admin").await.is_ok());
}

/// While billing makes no progress new calls wait, but nobody loses a model over it: a choice and
/// a new agent's model still go by the plan.
#[tokio::test]
async fn a_pause_refuses_calls_and_keeps_choices() {
    let f = fixture().await;
    let access = Access(&f);
    let catalog = f.repo().agent_model_catalog(AGENT).await.unwrap();
    let (cloud, owners) = run(&catalog, CLOUD, ModelRole::Standard, "alice");
    let process = Process::start();
    let runtime = process.runtime(&f, "alice");
    sqlx::raw_sql(
        "UPDATE billing_link SET switched_on=1,first_connected_at=1,state='charging',lost_at=1;
        INSERT INTO billing_catalog_access VALUES('alice',1,'none',1);",
    )
    .execute(&f.storage.app)
    .await
    .unwrap();
    let error = runtime
        .tokens_for(&cloud, &owners, &access)
        .await
        .unwrap_err();
    assert!(CatalogBlocked::in_error(&error).is_some());
    let live = access.live_access("alice", "chat", AGENT).await.unwrap();
    assert!(live.owner_tier_allows_model("cloud-model", ""));
    f.add_agent("alice-second", "alice").await;
    adopt(&f, "alice", "alice-second", CLOUD).await.unwrap();
    // Reached again.
    sqlx::query("UPDATE billing_link SET lost_at=NULL")
        .execute(&f.storage.app)
        .await
        .unwrap();
    assert!(runtime.tokens_for(&cloud, &owners, &access).await.is_ok());
}

const REASONS: [CatalogReason; 5] = [
    CatalogReason::NotIncluded,
    CatalogReason::NoBalance,
    CatalogReason::UsedUp,
    CatalogReason::BillingAway,
    CatalogReason::AdminsOnly,
];
const STAGES: [Stage; 3] = [Stage::Paused, Stage::Expired, Stage::Refused];

/// Every sentence: credit is named only to a payer who can buy some, a payer always learns the
/// reason, and everybody else reads the one neutral sentence. All of them are recognised.
#[test]
fn each_reader_gets_the_sentence_for_the_reason_and_the_stage() {
    let payer = |can_buy, given_plus| Reader::Payer {
        can_buy,
        given_plus,
    };
    for reason in REASONS {
        for stage in STAGES {
            assert_eq!(text(reason, stage, Reader::Other), READER_TEXT);
            for given_plus in [false, true] {
                for can_buy in [false, true] {
                    let sentence = text(reason, stage, payer(can_buy, given_plus));
                    assert_ne!(sentence, READER_TEXT);
                    assert_eq!(refusal_text(sentence), Some(sentence));
                    let sold = matches!(reason, CatalogReason::NoBalance | CatalogReason::UsedUp);
                    assert_eq!(offers_credit(sentence), can_buy && sold, "{sentence}");
                }
            }
        }
    }
    let used_up = |stage, can_buy| text(CatalogReason::UsedUp, stage, payer(can_buy, false));
    assert_eq!(
        used_up(Stage::Paused, true),
        "Your included usage and credit are used up. Add credit and this chat continues by itself."
    );
    assert_eq!(
        used_up(Stage::Paused, false),
        "Your included usage and credit are used up. This chat continues by itself when you have \
         usage again."
    );
    assert_eq!(
        used_up(Stage::Expired, true),
        "Your included usage and credit are used up. Add credit, then press Resume."
    );
    assert_eq!(
        used_up(Stage::Refused, true),
        "Your included usage and credit are used up. Add credit, then send your message again."
    );
    for stage in [Stage::Expired, Stage::Refused] {
        assert_eq!(
            used_up(stage, false),
            "Your included usage and credit are used up."
        );
    }
    let no_balance = |given_plus, can_buy| {
        text(
            CatalogReason::NoBalance,
            Stage::Paused,
            payer(can_buy, given_plus),
        )
    };
    assert_eq!(
        no_balance(false, true),
        "Catalog models need Plus or credit. Add credit, upgrade, or connect your own model."
    );
    assert_eq!(
        no_balance(false, false),
        "Catalog models need Plus or credit. Connect your own model."
    );
    assert_eq!(
        no_balance(true, true),
        "Catalog models need credit. Add credit, or connect your own model."
    );
    assert_eq!(
        no_balance(true, false),
        "Catalog models need credit. Connect your own model."
    );
    let away = |stage| text(CatalogReason::BillingAway, stage, payer(true, true));
    assert_eq!(
        STAGES.map(away),
        [
            "Catalog models are temporarily unavailable. This chat continues by itself.",
            "Catalog models are temporarily unavailable. Press Resume to try again.",
            "Catalog models are temporarily unavailable. Please try again later.",
        ]
    );
    assert_eq!(refusal_text("Agent unavailable"), None);
}

/// Billing's own answers reach the refusal with their reason and the payer, and the sentence
/// offers credit only while some is for sale to that person. An administrator's agent is never
/// refused, whatever billing says.
#[tokio::test]
async fn billing_reasons_reach_the_refusal_and_never_an_administrators_agent() {
    let f = fixture().await;
    let access = Access(&f);
    let catalog = f.repo().agent_model_catalog(AGENT).await.unwrap();
    let process = Process::start();
    let runtime = process.runtime(&f, "alice");
    let (cloud, owners) = run(&catalog, CLOUD, ModelRole::Standard, "alice");
    let (_, members) = run(&catalog, CLOUD, ModelRole::Standard, "admin");
    sqlx::query("UPDATE billing_link SET switched_on=1,first_connected_at=1,state='charging'")
        .execute(&f.storage.app)
        .await
        .unwrap();
    let repo = f.repo();
    let accounts = repo.access();
    for (stored, reason) in [
        ("used_up", CatalogReason::UsedUp),
        ("no_balance", CatalogReason::NoBalance),
    ] {
        sqlx::query("INSERT OR REPLACE INTO billing_catalog_access VALUES('alice',0,?,1)")
            .bind(stored)
            .execute(&f.storage.app)
            .await
            .unwrap();
        for (run, owner) in [(&owners, true), (&members, false)] {
            let error = runtime.tokens_for(&cloud, run, &access).await.unwrap_err();
            let blocked = CatalogBlocked::in_error(&error).unwrap();
            assert_eq!(
                (blocked.owner, blocked.reason, blocked.payer.as_str()),
                (owner, reason, "alice")
            );
            assert_eq!(error.to_string(), READER_TEXT);
        }
        let error = runtime
            .tokens_for(&cloud, &owners, &access)
            .await
            .unwrap_err();
        let sentence = refused_text(&accounts, &error).await.unwrap();
        assert!(!offers_credit(sentence), "{sentence}");
        for (buyers, sold) in [("[\"alice\"]", true), ("[\"admin\"]", false)] {
            sqlx::query("UPDATE billing_link SET offers=?")
                .bind(format!("{{\"offers\":[{{}}],\"buyers\":{buyers}}}"))
                .execute(&f.storage.app)
                .await
                .unwrap();
            let sentence = refused_text(&accounts, &error).await.unwrap();
            assert_eq!(offers_credit(sentence), sold, "{sentence}");
            let reader = payer_reader(&accounts, "alice").await.unwrap();
            assert_eq!(text(reason, Stage::Refused, reader), sentence);
        }
        sqlx::query("UPDATE billing_link SET offers=NULL")
            .execute(&f.storage.app)
            .await
            .unwrap();
    }
    sqlx::query("UPDATE billing_link SET lost_at=1")
        .execute(&f.storage.app)
        .await
        .unwrap();
    f.add_agent("admins", "admin").await;
    for allowed in [0, 1] {
        sqlx::query("INSERT OR REPLACE INTO billing_catalog_access VALUES('admin',?,'used_up',1)")
            .bind(allowed)
            .execute(&f.storage.app)
            .await
            .unwrap();
        let live = access.live_access("admin", "chat", "admins").await.unwrap();
        assert_eq!(CatalogBlocked::of(&live), None);
    }
}

/// A model marked "Administrators only" after a run took it over refuses the run's next call,
/// whoever chats, because the payer is no administrator; the run itself stays authorized. The
/// next allowed model answers instead, also another catalog one, and with none left the reason is
/// the model and never a balance. An administrator's agent keeps it.
#[tokio::test]
async fn a_model_for_administrators_only_is_refused_by_its_payer() {
    let f = fixture().await;
    republish(&f, |entries| {
        entries.insert("spare".into(), entry("spare", Transport::DEEPSEEK, "text"));
        entries.insert(
            "painter".into(),
            entry("painter", Transport::OPENAI_API, "image"),
        );
    })
    .await;
    for id in ["spare", "painter"] {
        let revision = f.repo().platform_roster().await.unwrap().unwrap().revision;
        f.repo()
            .platform_credential_set(id, revision, Some("synthetic"), "admin")
            .await
            .unwrap();
    }
    republish(&f, |_| {}).await;
    let (spare, painter) = ("platform:spare", "platform:painter");
    adopt(&f, "alice", AGENT, spare).await.unwrap();
    adopt(&f, "alice", AGENT, painter).await.unwrap();
    let all = f.repo().agent_model_catalog(AGENT).await.unwrap();
    let access = Access(&f);
    let process = Process::start();
    let runtime = process.runtime(&f, "alice");
    let (cloud, owners) = run(&all, CLOUD, ModelRole::Standard, "alice");
    let (_, members) = run(&all, CLOUD, ModelRole::Standard, "admin");
    let judge = pin(&f, AGENT, JUDGE).await;
    f.add_agent("admins", "admin").await;
    adopt(&f, "admin", "admins", CLOUD).await.unwrap();
    let theirs = pin(&f, "admins", CLOUD).await;
    let refused = |plan: SelectionPlan| {
        let (runtime, access) = (&runtime, &access);
        async move {
            let mut plan = plan;
            let pinned = runtime.pin_model_plan(&mut plan, "alice", Some("chat"), access);
            let error = pinned.await.unwrap_err();
            CatalogBlocked::in_error(&error).unwrap().reason
        }
    };
    let (paints, pictures) = run(&all, painter, ModelRole::Image, "alice");
    assert!(runtime.tokens_for(&cloud, &owners, &access).await.is_ok());
    assert!(runtime
        .tokens_for(&paints, &pictures, &access)
        .await
        .is_ok());

    republish(&f, only_administrators("cloud")).await;
    republish(&f, only_administrators("judge")).await;
    republish(&f, only_administrators("painter")).await;
    // A picture is judged like a reply.
    for (selection, run, owner) in [
        (&cloud, &owners, true),
        (&cloud, &members, false),
        (&paints, &pictures, true),
    ] {
        let error = runtime
            .tokens_for(selection, run, &access)
            .await
            .unwrap_err();
        let blocked = CatalogBlocked::in_error(&error).unwrap();
        assert_eq!(
            (blocked.owner, blocked.reason, blocked.payer.as_str()),
            (owner, CatalogReason::AdminsOnly, "alice")
        );
        assert!(runtime.run_candidate(run, &access).await.is_ok());
    }
    let error = f
        .repo_as("alice")
        .platform_dispatch_tokens("alice", AGENT, &judge)
        .await
        .unwrap_err();
    assert!(CatalogBlocked::in_error(&error).is_some());
    f.repo_as("admin")
        .platform_dispatch_tokens("admin", "admins", &theirs)
        .await
        .unwrap();

    // Without the owner's own model, which would stand in.
    let catalog = roster(&f, |roster| roster.entry_ids.retain(|id| id != OWN)).await;
    let alone = catalog.resolve(AGENT).unwrap();
    assert_eq!(refused(alone.clone()).await, CatalogReason::AdminsOnly);
    // Neither the plan nor a balance would open it, so nobody is told to pay and nothing waits.
    switch(&f, false).await;
    assert_eq!(refused(alone.clone()).await, CatalogReason::AdminsOnly);
    let backed = roster(&f, |roster| {
        roster.aliases.insert(CLOUD.into(), vec![spare.into()]);
    })
    .await
    .resolve(AGENT)
    .unwrap();
    assert_eq!(refused(backed.clone()).await, CatalogReason::NotIncluded);
    switch(&f, true).await;
    let mut plan = backed;
    runtime
        .pin_model_plan(&mut plan, "alice", Some("chat"), &access)
        .await
        .unwrap();
    assert_eq!(entries(&plan), [spare]);
}

/// Nobody but an administrator is offered or can take over a model for administrators only, and
/// the refusal names the model and not the plan. What is saved already stays saved.
#[tokio::test]
async fn a_model_for_administrators_only_is_no_choice() {
    use crate::api::selection::{manager_view, response, save_catalog};
    const CLOSED: &str = "This model isn't available for your account. Choose another model.";
    let f = fixture().await;
    republish(&f, only_administrators("cloud")).await;
    let repo = f.repo_as("alice");
    let ids = |choices: Value| {
        let models = choices["available_platform_models"].as_array().unwrap();
        models.iter().map(|m| m["id"].clone()).collect::<Vec<_>>()
    };
    let choices = repo.account_model_choices("alice").await.unwrap();
    assert_eq!(ids(choices), [JUDGE, LAYA]);
    let choices = repo.account_model_choices("admin").await.unwrap();
    assert_eq!(ids(choices), [CLOUD, JUDGE, LAYA]);
    f.add_agent("second", "alice").await;
    let error = adopt(&f, "alice", "second", CLOUD).await.unwrap_err();
    assert_eq!(error.to_string(), CLOSED);
    let saved = repo.account_model_preferences("alice").await.unwrap();
    let error = repo
        .save_account_model_preferences(
            "alice",
            &Preferences {
                default_entry_id: Some(CLOUD.into()),
                ..saved
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), CLOSED);

    let process = Process::start();
    let runtime = process.runtime(&f, "alice");
    let alice = json!({"_user_id":"alice"});
    let catalog = f.repo().agent_model_catalog(AGENT).await.unwrap();
    let page = response(&runtime, &alice, AGENT, &catalog).await.unwrap().0;
    assert_eq!(page["available_entries"], json!([OWN, JUDGE, LAYA]));
    // Its row on the Models page says so, and nobody but an administrator can have it checked.
    let health = &page["health"];
    assert_eq!(health[CLOUD]["reason"], "administrators_only");
    assert_eq!(
        (&health[CLOUD]["active"], &health[CLOUD]["can_clear"]),
        (&json!(false), &json!(false))
    );
    assert_eq!(health[JUDGE]["active"], true);
    let ask = |entry: &str| crate::api::health::Request {
        entry_id: entry.into(),
        agent_id: Some(AGENT.into()),
        catalog: false,
    };
    let refused = crate::api::health::check(&runtime, alice.clone(), ask(CLOUD)).await;
    assert!(format!("{:?}", refused.unwrap_err()).contains(crate::api::health::CLOSED));
    crate::api::health::check(&runtime, alice.clone(), ask(JUDGE))
        .await
        .unwrap();
    let target = crate::health::admin_entry_target("cloud");
    assert!(repo.probe_closed("alice", &target).await.unwrap());
    assert!(!repo.probe_closed("admin", &target).await.unwrap());
    let mut view = manager_view(&runtime, &alice, AGENT).await.unwrap();
    let roles = &mut view.agent_models.get_mut(AGENT).unwrap().roles;
    roles.insert(ModelRole::Helper, RoleAssignment::new(CLOUD));
    let error = save_catalog(&runtime, &alice, AGENT, view, &BTreeSet::new())
        .await
        .unwrap_err();
    assert!(format!("{error:?}").contains(CLOSED), "{error:?}");
}

/// What owners can't be charged for fairly: a picture, and a reply whose input nobody reports
/// once it is stopped. For administrators only, any model will do.
#[test]
fn only_models_with_a_countable_stopped_reply_can_be_sold() {
    use Transport::{Local, Typesafe};
    for (transport, capability, sellable) in [
        (Transport::ANTHROPIC_API, "text", true),
        (Typesafe, "decision", true),
        (Local, "decision", true),
        (Transport::ANTHROPIC_API, "image", false),
        (Transport::DEEPSEEK, "text", false),
        (Transport::OPENAI_API, "text", false),
    ] {
        let mut model = entry("model", transport, capability);
        let what = format!("{:?} {capability}", model.transport);
        assert_eq!(model.unsellable().is_none(), sellable, "{what}");
        if model.transport != Local {
            model.administrators_only = true;
            assert!(model.unsellable().is_none(), "{what}");
        }
    }
}

/// Bridge models serve owners until billing starts to charge, and from then on administrators
/// only, whatever the entry says and also when billing is switched off again.
#[tokio::test]
async fn bridge_models_close_when_charging_starts() {
    let f = fixture().await;
    let bridge = Entry {
        bridge_client: Some("client".into()),
        ..entry("claude", Transport::ClaudeBridge, "text")
    };
    assert!(!bridge.administrators_only && !bridge.sold());
    let repo = f.repo();
    for (change, open) in [
        ("switched_on=1,first_connected_at=1,state='waiting'", true),
        ("state='charging',charging_since=5", false),
        ("state='check_needed'", false),
        ("switched_on=0", false),
    ] {
        sqlx::raw_sql(&format!("UPDATE billing_link SET {change}"))
            .execute(&f.storage.app)
            .await
            .unwrap();
        for (payer, open) in [("alice", open), ("admin", true)] {
            let catalog = repo.access().owner_catalog(payer).await.unwrap();
            assert_eq!(!closed(&catalog, &bridge), open, "{payer}: {change}");
            assert!(open || !offered(&catalog, &bridge));
        }
    }
    let live = Access(&f)
        .live_access("alice", "chat", AGENT)
        .await
        .unwrap();
    let blocked = CatalogBlocked::of_entry(&live, &bridge).unwrap();
    assert_eq!(blocked.reason, CatalogReason::AdminsOnly);
}
