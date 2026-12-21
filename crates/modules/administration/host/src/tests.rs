//! Handler tests over a real `StoreCore` and a recording host.
#![allow(clippy::unwrap_used)]

use crate::tools::{execute, Call};
use crate::{dashboard, notices, watch, AdministrationHost, Pending, SessionAccess};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Mutex;
use tokio_util::sync::CancellationToken;
use webagent_access::Permission;
use webagent_administration::dashboard::SchedulerRequest;
use webagent_host_core::test_support::store_core;
use webagent_host_core::StoreCore;

const SID: &str = "11111111-1111-4111-8111-111111111111";
const RUN: &str = "22222222-2222-4222-8222-222222222222";

/// One socket request the handlers sent.
#[derive(Clone, Debug)]
struct Sent {
    socket: &'static str,
    name: String,
    args: Value,
    trusted: Option<Value>,
}

struct Fake {
    store: StoreCore,
    gate: webagent_gate::Gate,
    sent: Mutex<Vec<Sent>>,
    permission: Permission,
    administrator: bool,
    /// When set, authority is refused with this message.
    refuse: Option<&'static str>,
    /// When set, the authority lookup fails as unavailable rather than refused.
    unavailable: bool,
    settings: Value,
    /// Whether Codebase Admin supplies the call, so live-checkout tools get the grant.
    checkout: bool,
    broker_reply: fn(&str, &Value) -> Value,
    worker_reply: fn(&str, &Value) -> Value,
    events: Mutex<Vec<(String, String)>>,
    /// The agents opted into repository notices (`None`: unknown).
    notice_agents: Option<std::collections::HashSet<String>>,
}

impl Fake {
    async fn new(root: &Path) -> Self {
        Self {
            store: store_core(root, "admin").await,
            gate: webagent_gate::Gate::new(),
            sent: Mutex::new(Vec::new()),
            permission: Permission::Auto,
            administrator: true,
            refuse: None,
            unavailable: false,
            settings: json!({}),
            checkout: false,
            broker_reply: |_, _| json!({"status":"success","output":{"status":"success"}}),
            worker_reply: |_, _| json!({"status":"success","output":"worker"}),
            events: Mutex::new(Vec::new()),
            notice_agents: None,
        }
    }
    fn sent(&self) -> Vec<Sent> {
        self.sent.lock().unwrap().clone()
    }
    fn push(&self, socket: &'static str, name: &str, args: &Value, trusted: Option<Value>) {
        let sent = Sent {
            socket,
            name: name.into(),
            args: args.clone(),
            trusted,
        };
        self.sent.lock().unwrap().push(sent);
    }
}

impl AdministrationHost for Fake {
    fn store(&self) -> &StoreCore {
        &self.store
    }
    fn actor(&self) -> &str {
        "admin"
    }
    fn gate(&self) -> &webagent_gate::Gate {
        &self.gate
    }
    fn session_agent<'a>(&'a self, _sid: &'a str) -> Pending<'a, Result<String>> {
        Box::pin(async { Ok("shared_default".to_owned()) })
    }
    fn run<'a>(&'a self, run_id: &'a str) -> Pending<'a, Result<Value>> {
        Box::pin(async move { Ok(json!({"id":run_id,"session_id":SID,"status":"running"})) })
    }
    fn access<'a>(
        &'a self,
        sid: &'a str,
        tools: &'a [(&'a str, &'a str)],
    ) -> Pending<'a, Result<Option<SessionAccess>>> {
        Box::pin(async move {
            if sid != SID {
                return Ok(None);
            }
            Ok(Some(SessionAccess {
                agent: "shared_default".into(),
                active: true,
                admitted: true,
                permissions: tools.iter().map(|_| self.permission).collect(),
                settings: self.settings.clone(),
                fingerprint: format!("{:?}", self.permission),
            }))
        })
    }
    fn administrator<'a>(&'a self, _sid: &'a str) -> Pending<'a, Result<bool>> {
        Box::pin(async { Ok(self.administrator) })
    }
    fn fingerprint<'a>(
        &'a self,
        _sid: &'a str,
        _run_id: &'a str,
        name: &'a str,
    ) -> Pending<'a, Result<String>> {
        Box::pin(async move {
            if self.unavailable {
                return Err(anyhow::anyhow!("store busy").context(crate::Unavailable));
            }
            match self.refuse {
                Some(message) => bail!(message),
                None => Ok(format!("authority:{name}")),
            }
        })
    }
    fn admit<'a>(
        &'a self,
        sid: &'a str,
        run_id: &'a str,
        name: &'a str,
        _args: &'a Value,
    ) -> Pending<'a, Result<String>> {
        self.fingerprint(sid, run_id, name)
    }
    fn worker<'a>(
        &'a self,
        name: &'a str,
        args: &'a Value,
        _sid: &'a str,
        trusted: Option<Value>,
        _cancel: CancellationToken,
    ) -> Pending<'a, Result<Value>> {
        self.push("worker", name, args, trusted);
        let reply = (self.worker_reply)(name, args);
        Box::pin(async move { Ok(reply) })
    }
    fn checkout<'a>(
        &'a self,
        _sid: &'a str,
        _run: &'a Value,
        _name: &'a str,
        trusted: Option<Value>,
    ) -> Pending<'a, Option<Value>> {
        let grant = self.checkout;
        Box::pin(async move {
            if !grant {
                return trusted;
            }
            let mut trusted = trusted.unwrap_or_else(|| json!({}));
            trusted["checkout"] = json!(true);
            Some(trusted)
        })
    }
    fn broker<'a>(
        &'a self,
        name: &'a str,
        args: &'a Value,
        _sid: &'a str,
        trusted: Option<Value>,
        _cancel: CancellationToken,
    ) -> Pending<'a, Result<Value>> {
        self.push("broker", name, args, trusted);
        let reply = (self.broker_reply)(name, args);
        Box::pin(async move { Ok(reply) })
    }
    fn shutoff(&self) -> Pending<'_, Result<bool>> {
        Box::pin(async { Ok(false) })
    }
    fn record<'a>(
        &'a self,
        _agent: Option<&'a str>,
        docs: Vec<(String, Value)>,
        _sid: &'a str,
        kind: &'a str,
        _payload: &'a Value,
    ) -> Pending<'a, Result<()>> {
        Box::pin(async move {
            for (key, value) in &docs {
                self.store.put(key, value).await?;
                self.events
                    .lock()
                    .unwrap()
                    .push((kind.to_owned(), key.clone()));
            }
            Ok(())
        })
    }
    fn repository<'a>(&'a self, _sid: &'a str) -> Pending<'a, Result<Value>> {
        Box::pin(async { Ok(json!({"agent_id":"shared_default","revision":1,"connections":[]})) })
    }
    fn optimization_settings(&self, settings: Option<Value>) -> Result<Value> {
        Ok(settings.unwrap_or_else(|| json!({"default":true})))
    }
    fn optimization_generation(&self) -> Option<String> {
        None
    }
    fn abilities_version(&self) -> String {
        "abilities".into()
    }
    fn stopping(&self) -> CancellationToken {
        CancellationToken::new()
    }
    fn repository_notice_agents(
        &self,
    ) -> Pending<'_, Result<Option<std::collections::HashSet<String>>>> {
        Box::pin(async { Ok(self.notice_agents.clone()) })
    }
}

async fn call(host: &Fake, name: &str, args: Value) -> Result<Value> {
    let run = json!({"id":RUN,"session_id":SID,"asset_revision":"rev-1"});
    let call = Call {
        sid: SID,
        run_id: RUN,
        run: &run,
        agent: "shared_default",
        name,
        args: &args,
        pending_id: "call-1",
        policy_version: 3,
    };
    execute(host, call, CancellationToken::new()).await
}

fn root() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

#[tokio::test]
async fn broker_calls_carry_authority_and_register_renewal_only_for_long_work() {
    let dir = root();
    let host = Fake::new(dir.path()).await;
    call(
        &host,
        "build_work",
        json!({"action":"status","task_id":"t"}),
    )
    .await
    .unwrap();
    assert!(host
        .store
        .get(&format!("administrator_host:{SID}"))
        .await
        .unwrap()
        .is_none());
    call(
        &host,
        "build_work",
        json!({"action":"finish","task_id":"task-0001","x":null}),
    )
    .await
    .unwrap();
    let renewal = host
        .store
        .get(&format!("administrator_host:{SID}"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(renewal["tool_name"], "build_work_finish");
    assert_eq!(renewal["access_fingerprint"], "authority:build_work_finish");
    let sent = host.sent();
    let finish = sent.last().unwrap();
    assert_eq!(finish.socket, "broker");
    assert!(
        finish.args.get("x").is_none(),
        "nulls are dropped before the broker"
    );
    assert!(finish.args["request_id"]
        .as_str()
        .unwrap()
        .starts_with("broker-"));
    let trusted = finish.trusted.as_ref().unwrap();
    assert_eq!(trusted["user_id"], "admin");
    assert_eq!(trusted["access_fingerprint"], "authority:build_work_finish");
}

#[tokio::test]
async fn refused_authority_never_reaches_the_broker() {
    let dir = root();
    let mut host = Fake::new(dir.path()).await;
    host.refuse = Some("Authorization rejected");
    let error = call(
        &host,
        "build_work",
        json!({"action":"finish","task_id":"t"}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.to_string(), "Authorization rejected");
    assert!(host.sent().is_empty());
}

#[tokio::test]
async fn live_files_use_the_worker_with_the_run_revision() {
    let dir = root();
    let host = Fake::new(dir.path()).await;
    call(&host, "file_read", json!({"path":"src/a.rs","limit":null}))
        .await
        .unwrap();
    let sent = host.sent();
    assert_eq!(sent[0].socket, "worker");
    assert_eq!(sent[0].args, json!({"path":"src/a.rs"}));
    assert_eq!(sent[0].trusted, Some(json!({"codebase_revision":"rev-1"})));
    call(
        &host,
        "file_read",
        json!({"path":"src/a.rs","broker_id":"new"}),
    )
    .await
    .unwrap();
    // "new" is not for reads: the read stays on published source.
    assert_eq!(host.sent()[1].socket, "worker");
}

/// Live-checkout tools ask the host for the grant; other worker tools never get it.
#[tokio::test]
async fn only_live_checkout_tools_carry_the_host_grant() {
    let dir = root();
    let mut host = Fake::new(dir.path()).await;
    host.checkout = true;
    call(&host, "file_read", json!({"path":"src/a.rs"}))
        .await
        .unwrap();
    call(&host, "checkout_edit", json!({"path":"src/a.rs"}))
        .await
        .unwrap();
    call(&host, "terminal_list", json!({})).await.unwrap();
    let sent = host.sent();
    let granted = Some(json!({"codebase_revision":"rev-1","checkout":true}));
    assert_eq!(sent[0].trusted, granted);
    assert_eq!(sent[1].trusted, granted);
    assert_eq!(sent[2].name, "terminal_list");
    assert_eq!(sent[2].trusted, None);
}

/// Stream D2: checkout_edit's bytes are written by the broker, never the worker, as the
/// administrator who runs the agent; a refusal is reported, not hidden.
#[tokio::test]
async fn checkout_edits_are_written_by_the_broker_for_an_administrator() {
    let dir = root();
    let mut host = Fake::new(dir.path()).await;
    host.checkout = true;
    host.worker_reply = |_, _| {
        json!({"status":"prepared","output":"edited","previous_sha256":"a".repeat(64),
            "write":{"action":"write","path":"config/x.json","content":"{}","encoding":"utf-8",
                "expected_sha256":"a".repeat(64)}})
    };
    host.broker_reply = |_, _| json!({"status":"success","output":{"sha256":"b".repeat(64)}});
    let reply = call(
        &host,
        "checkout_edit",
        json!({"path":"config/x.json","content":"{}"}),
    )
    .await
    .unwrap();
    assert_eq!(reply["status"], "success");
    assert_eq!(reply["sha256"], "b".repeat(64));
    let sent = host.sent();
    assert_eq!(
        (sent[1].socket, sent[1].name.as_str()),
        ("broker", "checkout_write")
    );
    assert_eq!(sent[1].args["path"], "config/x.json");
    let trusted = sent[1].trusted.clone().unwrap();
    assert_eq!(
        (
            trusted["user_id"].as_str(),
            trusted["administrator"].as_bool()
        ),
        (Some("admin"), Some(true))
    );
    // The broker's refusal (a changed file, a non-administrator) comes back as a failure.
    host.broker_reply =
        |_, _| json!({"status":"failed","output":"File changed; reload before saving"});
    let reply = call(
        &host,
        "checkout_edit",
        json!({"path":"config/x.json","content":"{}"}),
    )
    .await
    .unwrap();
    assert_eq!(reply["status"], "failed");
    assert!(reply["output"].as_str().unwrap().contains("File changed"));
    // A worker refusal never reaches the broker.
    host.worker_reply =
        |_, _| json!({"status":"failed","output":"Path must be a live-checkout source path"});
    let before = host.sent().len();
    call(&host, "checkout_edit", json!({"path":"data/x"}))
        .await
        .unwrap();
    assert_eq!(host.sent().len(), before + 1);
}

#[tokio::test]
async fn live_checkout_git_needs_a_current_administrator() {
    let dir = root();
    let mut host = Fake::new(dir.path()).await;
    host.administrator = false;
    let args = json!({"repo":"__root__","operation":"status"});
    assert!(call(&host, "git_tool", args.clone()).await.is_err());
    host.administrator = true;
    call(&host, "git_tool", args).await.unwrap();
    let sent = host.sent();
    assert_eq!(sent[0].name, "administrator_file_git");
    assert_eq!(sent[0].args["action"], "git_tool");
}

#[tokio::test]
async fn performance_needs_an_installed_plugin() {
    let dir = root();
    let host = Fake::new(dir.path()).await;
    let error = call(&host, "performance_work", json!({"action":"status"}))
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "Optimization plugin unavailable");
    let smuggled = json!({"action":"status","settings":{}});
    assert!(call(&host, "performance_work", smuggled).await.is_err());
}

#[tokio::test]
async fn repository_access_reads_without_verification() {
    let dir = root();
    let host = Fake::new(dir.path()).await;
    let value = call(&host, "repository_access", json!({"verify_remote":false}))
        .await
        .unwrap();
    assert_eq!(value["output"]["mutations_performed"], false);
    assert!(call(&host, "repository_access", json!({"token":"x"}))
        .await
        .is_err());
}

#[tokio::test]
async fn notices_follow_current_tool_access() {
    let dir = root();
    let mut host = Fake::new(dir.path()).await;
    host.settings = json!({"git_control":{"notify_repo_changes":true}});
    host.broker_reply = |_, _| json!({"status":"success","output":{"notices":[],"total":0}});
    host.store
        .put(
            &format!("administrator_notice:{SID}"),
            &json!({"dirty":true}),
        )
        .await
        .unwrap();
    let shown = notices::read(&host, SID).await.unwrap();
    assert_eq!(shown["notice"]["dirty"], true);
    assert_eq!(shown["build_notices_unavailable"], false);
    host.permission = Permission::Ask;
    let gated = notices::read(&host, SID).await.unwrap();
    assert!(
        gated["notice"].is_null(),
        "an approval-gated Git tool hides the notice"
    );
    host.permission = Permission::Off;
    let review = notices::review(&host, SID, &"a".repeat(64))
        .await
        .unwrap_err();
    assert_eq!(review.0.as_u16(), 403);
    let missing = notices::read(&host, "33333333-3333-4333-8333-333333333333").await;
    assert_eq!(missing.unwrap_err().0.as_u16(), 404);
}

#[tokio::test]
async fn repository_notices_look_only_at_sessions_of_opted_in_agents() {
    let dir = root();
    let mut host = Fake::new(dir.path()).await;
    host.settings = json!({"git_control":{"notify_repo_changes":true}});
    host.store
        .put(
            &format!("session:{SID}"),
            &json!({"id":SID,"status":"active","agent_id":"shared_default","created_at":1}),
        )
        .await
        .unwrap();
    let watched = |host: &Fake| {
        host.sent()
            .iter()
            .filter(|sent| sent.name == "administrator_git_watch")
            .count()
    };
    host.notice_agents = Some(std::collections::HashSet::new());
    watch::repository_notices(&host).await.unwrap();
    assert_eq!(watched(&host), 0, "no agent opted in: nothing is watched");
    host.notice_agents = Some(["other_agent".to_owned()].into());
    watch::repository_notices(&host).await.unwrap();
    assert_eq!(
        watched(&host),
        0,
        "another agent's opt-in does not cover this session"
    );
    host.notice_agents = Some(["shared_default".to_owned()].into());
    watch::repository_notices(&host).await.unwrap();
    assert_eq!(watched(&host), 1);
    // Unknown (the plain flags could not be read): every active session, as before.
    host.notice_agents = None;
    watch::repository_notices(&host).await.unwrap();
    assert_eq!(watched(&host), 2);
    // An opted-in agent whose Git tool needs approval is still not watched.
    host.notice_agents = Some(["shared_default".to_owned()].into());
    host.permission = Permission::Ask;
    watch::repository_notices(&host).await.unwrap();
    assert_eq!(watched(&host), 2);
}

#[tokio::test]
async fn renewal_revokes_jobs_whose_authority_changed() {
    let dir = root();
    let mut host = Fake::new(dir.path()).await;
    let record = json!({"session_id":SID,"run_id":RUN,"tool_name":"build_work",
        "access_fingerprint":"authority:build_work"});
    host.store
        .put(&format!("administrator_host:{SID}"), &record)
        .await
        .unwrap();
    watch::renew_jobs(&host).await.unwrap();
    assert_eq!(host.sent()[0].name, "administrator_host_lease");
    host.refuse = Some("revoked");
    watch::renew_jobs(&host).await.unwrap();
    assert_eq!(host.sent()[1].name, "administrator_host_revoke");
    // The revoke names why, so the job's failure says what changed.
    let reason = host.sent()[1].trusted.as_ref().unwrap()["revoke_reason"].clone();
    assert!(reason
        .as_str()
        .is_some_and(|r| r.starts_with("revoked: build ")));
    assert!(host.sent()[0]
        .trusted
        .as_ref()
        .unwrap()
        .get("revoke_reason")
        .is_none());
    assert!(host
        .store
        .get(&format!("administrator_host:{SID}"))
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn renewal_skips_a_job_whose_authority_lookup_is_unavailable() {
    let dir = root();
    let mut host = Fake::new(dir.path()).await;
    let record = json!({"session_id":SID,"run_id":RUN,"tool_name":"build_work",
        "access_fingerprint":"authority:build_work"});
    host.store
        .put(&format!("administrator_host:{SID}"), &record)
        .await
        .unwrap();
    host.unavailable = true;
    watch::renew_jobs(&host).await.unwrap();
    // Neither renewed nor revoked, and the record stays for the next pass.
    assert!(host.sent().is_empty());
    assert!(host
        .store
        .get(&format!("administrator_host:{SID}"))
        .await
        .unwrap()
        .is_some());
    host.unavailable = false;
    watch::renew_jobs(&host).await.unwrap();
    assert_eq!(host.sent()[0].name, "administrator_host_lease");
    let lease = host.sent()[0].trusted.as_ref().unwrap()["lease_until"]
        .as_u64()
        .unwrap();
    assert!(lease > webagent_host_core::now() + crate::LEASE_SECONDS - 10);
}

#[tokio::test]
async fn dashboard_requests_are_checked_before_the_broker() {
    let dir = root();
    let mut host = Fake::new(dir.path()).await;
    assert_eq!(
        dashboard::result(&host, "x").await.unwrap_err().0.as_u16(),
        400
    );
    let bad: SchedulerRequest =
        serde_json::from_value(json!({"action":"priority","priority":3})).unwrap();
    assert_eq!(
        dashboard::scheduler(&host, &bad)
            .await
            .unwrap_err()
            .0
            .as_u16(),
        400
    );
    assert!(host.sent().is_empty());
    host.broker_reply = |_, _| json!({"status":"success","output":{"job":null}});
    let job = "44444444-4444-4444-8444-444444444444";
    assert_eq!(
        dashboard::result(&host, job).await.unwrap_err().0.as_u16(),
        404
    );
    host.broker_reply = |_, _| json!({"status":"success","output":{"jobs":[]}});
    // `board` depends on whether a board service runs here, so only the broker part is fixed.
    assert_eq!(dashboard::list(&host).await.unwrap()["jobs"], json!([]));
    let sent = host.sent();
    assert_eq!(
        sent.last().unwrap().trusted.as_ref().unwrap()["session_id"],
        "00000000-0000-0000-0000-000000000000"
    );
}

/// A `find` reply lists the worker's best blocks with their ranges; without the matcher
/// the word ranking stands. Draft lookups are refused before any call.
#[tokio::test]
async fn find_lists_ranked_blocks_and_refuses_drafts() {
    let dir = root();
    let host = Fake::new(dir.path()).await;
    let found = json!({"find":true,"blocks":40,"limited":false,"candidates":[
        {"path":"web/a.css","start":3,"end":9,"name":".row:has(.menu)","gist":"Keeps the row inside the screen","text":"t","score":4.0},
        {"path":"web/b.js","start":1,"end":20,"name":"function open()","text":"t","score":2.0}]});
    let reply = crate::tools::ranked_blocks(
        &host,
        "s1",
        &json!({"query":"menu row","path":"web"}),
        json!({"status":"success","output":found.to_string()}),
        &webagent_administration::find_ranking::Ranking::default(),
        std::time::Instant::now(),
    )
    .await;
    let text = reply["output"].as_str().unwrap();
    assert!(
        text.starts_with("web/a.css:3-9  .row:has(.menu)\n    Keeps the row inside the screen\nweb/b.js:1-20  function open()\n"),
        "{text}"
    );
    assert!(
        text.contains("2 of 40 blocks shown, ranked by words only"),
        "{text}"
    );
    // The lookup is logged; a read inside a shown block marks it a hit at that rank.
    crate::find_log::read(
        &host,
        "s1",
        &json!({"path":"/code/web/b.js","offset":5,"limit":10}),
    )
    .await;
    let (outcome, rank): (String, Option<i64>) =
        sqlx::query_as("SELECT outcome,hit_rank FROM find_log WHERE session_id='s1'")
            .fetch_one(&host.store().review_pool)
            .await
            .unwrap();
    assert_eq!((outcome.as_str(), rank), ("hit", Some(2)));
    let refused = call(
        &host,
        "file_search",
        json!({"path":"web","query":"menu","find":true,"broker_id":"new"}),
    )
    .await
    .unwrap();
    assert_eq!(refused["error_kind"], "invalid_arguments");
    assert!(host.sent().is_empty());
}
