//! PERSONAL-REACH through the real host (`docs/security-spec.md` DATA-14): Alice chats on Bob's
//! agent and reaches only what came through Bob's agents; on her own agent and the app's she
//! reaches all of hers.
use crate::access::capabilities::Exposure;
use crate::access::{Permission, Relationship};
use crate::plus_tier_moved_tests::{add_tier, member, owned_agent};
use crate::runtime_tests::fixture;
use crate::store::session::FollowupQueueStoreExt;
use crate::store::StoreRootExt;
use crate::tools::native::orchestration::{in_scope, session_in_reach};
use crate::tools::native::{Call, NativeHost, PersonalReach};
use crate::tools::native_host::Host;
use crate::App;
use crate::State;
use anyhow::Result;
use axum::Json;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use tokio_util::sync::CancellationToken;
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore, CapabilityStore};
use webagent_accounts_host::AccountsStore;

const WEBHOOK_TOOLS: [&str; 4] = [
    "register_webhook",
    "list_webhooks",
    "get_webhook_log",
    "delete_webhook",
];
/// An agent id that is well formed but not in the directory.
const GONE: &str = "agent-00000000000000000000000000000000";

/// Alice, Bob, and an agent each of Alice, Bob and Carol; all on Plus, none an administrator.
pub(crate) struct People {
    pub(crate) alice: String,
    pub(crate) bob: String,
    pub(crate) own: String,
    pub(crate) bobs: String,
    pub(crate) carols: String,
}

pub(crate) async fn people(app: &App) -> People {
    add_tier(app, "plus").await;
    let alice = member(app, "reach-alice", "plus").await;
    let bob = member(app, "reach-bob", "plus").await;
    let carol = member(app, "reach-carol", "plus").await;
    app.store
        .set_agent_membership(&alice, "shared_default", Relationship::Member, 0)
        .await
        .unwrap();
    People {
        own: owned_agent(app, &alice).await,
        bobs: owned_agent(app, &bob).await,
        carols: owned_agent(app, &carol).await,
        alice,
        bob,
    }
}

/// `app` acting for `user`, as one of their requests does.
pub(crate) async fn as_user(app: &App, user: &str) -> App {
    let mut view = app.clone();
    view.store = app.store.for_user(user).await.unwrap();
    view.chat_actor = Some(user.to_owned());
    view.chat_access = None;
    view
}

/// A new chat of `view`'s person with `agent`.
pub(crate) async fn chat_with(view: &App, agent: &str) -> String {
    let Json(created) = crate::api::chat_sessions::create_session(
        State(view.clone()),
        Json(json!({"client_request_id": crate::uuid(), "title": "Reach", "agent_id": agent})),
    )
    .await
    .unwrap();
    created["id"].as_str().unwrap().to_owned()
}

/// Whether `agent`'s owner is within `reach`, read through `view`'s host.
async fn in_reach(view: &App, reach: &PersonalReach, agent: &str) -> bool {
    crate::tools::native::agent_owner_in_reach(&Host(view), reach, agent)
        .await
        .unwrap()
}

#[tokio::test]
async fn the_reach_follows_the_owner_of_each_chats_agent() {
    let (_root, app) = fixture().await;
    let p = people(&app).await;
    let view = as_user(&app, &p.alice).await;
    let host = Host(&view);
    for (agent, expected) in [
        ("shared_default", PersonalReach::All),
        (p.own.as_str(), PersonalReach::All),
        (p.bobs.as_str(), PersonalReach::Owner(p.bob.clone())),
    ] {
        let sid = chat_with(&view, agent).await;
        let (reach, _) = crate::tools::native::personal_reach(&host, &sid)
            .await
            .unwrap();
        assert_eq!(reach, expected, "{agent}");
    }
    // On Bob's agent only Bob's agents are in reach; an agent that is not there has no owner
    // and is in no reach but the whole one.
    let on_bobs = PersonalReach::Owner(p.bob.clone());
    assert!(in_reach(&view, &on_bobs, &p.bobs).await);
    for other in [
        p.own.as_str(),
        p.carols.as_str(),
        "shared_default",
        GONE,
        "not an agent",
    ] {
        assert!(!in_reach(&view, &on_bobs, other).await, "{other}");
    }
    assert!(in_reach(&view, &PersonalReach::All, GONE).await);
    assert_eq!(
        host.agent_owner(&p.bobs).await.unwrap(),
        Some(p.bob.clone())
    );
    assert_eq!(host.agent_owner(GONE).await.unwrap(), None);
}

/// Whether chat `sid`'s server browser signs in to the app at a test address.
async fn signs_in(host: &Host<'_>, sid: &str, allow: &[&str], block: &[&str]) -> bool {
    let list = |sites: &[&str]| sites.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    crate::browser::app_may_sign_in(
        host,
        sid,
        "https://app.example.test",
        &list(allow),
        &list(block),
    )
    .await
    .unwrap()
}

/// A browser signed in to the app reaches all the person's chats and agents, so the server
/// browser signs in only on the person's own agents and the app's, and only where the app's
/// address is an allowed site that is not blocked.
#[tokio::test]
async fn only_the_persons_own_agents_and_the_apps_sign_the_browser_in_to_the_app() {
    let (_root, app) = fixture().await;
    let p = people(&app).await;
    let view = as_user(&app, &p.alice).await;
    let host = Host(&view);
    let site = ["app.example.test"];
    for (agent, expected) in [
        ("shared_default", true),
        (p.own.as_str(), true),
        (p.bobs.as_str(), false),
    ] {
        let sid = chat_with(&view, agent).await;
        assert_eq!(signs_in(&host, &sid, &site, &[]).await, expected, "{agent}");
        assert!(!signs_in(&host, &sid, &[], &[]).await, "{agent}");
        assert!(!signs_in(&host, &sid, &site, &site).await, "{agent}");
    }
}

/// Turns Webhooks on at every level of `agent` and lets its tools run without asking, as its
/// owner can on the Abilities page.
async fn allow_webhooks(app: &App, agent: &str) {
    allow(app, agent, "webhooks", &WEBHOOK_TOOLS).await;
}

/// Turns `ability` on at every level of `agent` and lets `tools` run without asking.
pub(crate) async fn allow(app: &App, agent: &str, ability: &str, tools: &[&str]) {
    let mut levels = app.store.capability_levels(agent).await.unwrap();
    for id in ["operator", "member", "visitor"] {
        let mut level = levels.levels[id].clone();
        level
            .ability_exposure
            .insert(ability.into(), Exposure::Loaded);
        for tool in tools {
            level
                .tool_permissions
                .insert((*tool).into(), Permission::Auto);
        }
        levels = app
            .store
            .save_capability_level(agent, level, levels.revision)
            .await
            .unwrap();
    }
    let grants = app.store.agent_ability_permissions(agent).await.unwrap();
    let mut permissions: BTreeMap<String, Permission> =
        serde_json::from_value(grants["ability_permissions"].clone()).unwrap();
    permissions.insert(ability.into(), Permission::Auto);
    app.store
        .set_agent_ability_permissions(agent, grants["revision"].as_u64().unwrap(), permissions)
        .await
        .unwrap();
}

/// Records tool `name` of `ability` in chat `sid` of `view`'s person as an approved, running
/// call; returns its run and pending ids.
pub(crate) async fn approved_call(
    view: &App,
    sid: &str,
    agent: &str,
    ability: &str,
    name: &str,
    args: &Value,
) -> (String, String) {
    for (key, value) in [
        (
            format!("session_ability_state:{sid}"),
            json!({"revision":1,"active":["base",ability],"suppressed":[]}),
        ),
        (
            format!("session_mode:{sid}"),
            json!({"execution_mode":"ask","revision":1}),
        ),
    ] {
        view.store.put(&key, &value).await.unwrap();
    }
    let (rid, pending) = (crate::uuid(), crate::uuid());
    let run = json!({"id":rid,"session_id":sid,"agent_id":agent,"status":"running",
        "generation":"fixture","loaded_abilities":[ability],
        "pending":{"id":pending,"name":name,"state":"executing","arguments":args,
            "human_approved":true}});
    view.store.put(&format!("run:{rid}"), &run).await.unwrap();
    (rid, pending)
}

/// Runs webhook tool `name` in chat `sid` of `view`'s person as an approved, running call.
async fn webhook_tool(
    view: &App,
    sid: &str,
    agent: &str,
    name: &str,
    args: Value,
) -> Result<Value> {
    let (rid, pending) = approved_call(view, sid, agent, "webhooks", name, &args).await;
    crate::tools::native::webhooks::execute(
        &Host(view),
        Call {
            sid,
            run_id: &rid,
            generation: "fixture",
            pending_id: &pending,
        },
        name,
        &args,
        CancellationToken::new(),
    )
    .await
}

/// The ids of the webhooks `list_webhooks` shows in chat `sid`, sorted.
async fn listed(view: &App, sid: &str, agent: &str) -> Vec<String> {
    let listed = webhook_tool(view, sid, agent, "list_webhooks", json!({}))
        .await
        .unwrap();
    let mut ids: Vec<String> = listed["output"]["webhooks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|webhook| webhook["webhook_id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids
}

/// A webhook registered on Bob's agent is listed, read and revoked there; one registered on
/// Carol's agent stays hidden there; Alice's own agent sees both.
#[tokio::test]
async fn webhooks_stay_with_the_owner_whose_agent_registered_them() {
    let (_root, app) = fixture().await;
    let p = people(&app).await;
    for agent in [&p.own, &p.bobs, &p.carols] {
        allow_webhooks(&app, agent).await;
    }
    let view = as_user(&app, &p.alice).await;
    let on_bobs = chat_with(&view, &p.bobs).await;
    let on_carols = chat_with(&view, &p.carols).await;
    let on_own = chat_with(&view, &p.own).await;
    let mut ids = Vec::new();
    for (sid, agent) in [(&on_bobs, &p.bobs), (&on_carols, &p.carols)] {
        let made = webhook_tool(
            &view,
            sid,
            agent,
            "register_webhook",
            json!({"name":"Inbox"}),
        )
        .await
        .unwrap();
        assert_eq!(made["status"], "success", "{made}");
        ids.push(made["output"]["webhook_id"].as_str().unwrap().to_owned());
    }
    let (bobs_hook, carols_hook) = (ids[0].clone(), ids[1].clone());
    assert_eq!(listed(&view, &on_bobs, &p.bobs).await, [bobs_hook.clone()]);
    ids.sort();
    assert_eq!(listed(&view, &on_own, &p.own).await, ids);
    let log = webhook_tool(
        &view,
        &on_bobs,
        &p.bobs,
        "get_webhook_log",
        json!({"webhook_id": bobs_hook}),
    )
    .await
    .unwrap();
    assert_eq!(log["status"], "success", "{log}");
    for (name, args) in [
        ("get_webhook_log", json!({"webhook_id": carols_hook})),
        (
            "delete_webhook",
            json!({"webhook_id": carols_hook, "expected_revision": 1}),
        ),
    ] {
        let hidden = webhook_tool(&view, &on_bobs, &p.bobs, name, args)
            .await
            .unwrap_err();
        assert_eq!(
            hidden.to_string(),
            "invalid_arguments: Webhook not found",
            "{name}"
        );
    }
    let revoked = webhook_tool(
        &view,
        &on_bobs,
        &p.bobs,
        "delete_webhook",
        json!({"webhook_id": bobs_hook, "expected_revision": 1}),
    )
    .await
    .unwrap();
    assert_eq!(revoked["output"]["revoked"], true, "{revoked}");
    // The revoked webhook keeps its agent, so Bob's agent still lists it, as inactive.
    assert_eq!(listed(&view, &on_bobs, &p.bobs).await, [bobs_hook]);
    assert_eq!(listed(&view, &on_own, &p.own).await, ids);
}

/// A chat that Bob's agent started on Alice's own agent before the reach rule no longer
/// reports into her chat with Bob's agent; the report is dropped. A report from a chat on
/// Bob's agents is still for that chat (delivered, or staged for a later pass).
#[tokio::test]
async fn started_chats_report_back_only_within_the_receiving_chats_reach() {
    let (_root, app) = fixture().await;
    let p = people(&app).await;
    let view = as_user(&app, &p.alice).await;
    let on_bobs = chat_with(&view, &p.bobs).await;
    let staged = |event: &str| format!("background_notice:{on_bobs}:{event}");
    for (child_agent, event, title) in [
        (&p.own, "own", "From her own agent"),
        (&p.bobs, "bobs", "From Bob's agent"),
    ] {
        let key = staged(event);
        view.store
            .put(
                &key,
                &json!({"key":key,"event_key":event,"session_id":on_bobs,"source":"session",
                    "child_session_id":crate::uuid(),"child_title":title,
                    "child_agent_id":child_agent,"spawn":false,"status":"completed",
                    "run_id":crate::uuid(),"reply":"Done.","attachments":[],
                    "created_at":crate::now()}),
            )
            .await
            .unwrap();
    }
    crate::session_messaging::deliver_notices(&view)
        .await
        .unwrap();
    let queue = view.store.followup_queue(&on_bobs).await.unwrap();
    let queued = queue.to_string();
    assert!(view.store.get(&staged("own")).await.unwrap().is_none());
    assert!(!queued.contains("From her own agent"), "{queued}");
    assert!(
        view.store.get(&staged("bobs")).await.unwrap().is_some()
            || queued.contains("From Bob's agent"),
        "{queued}"
    );
}

/// Replacing a token on the abilities page keeps the owner it was first saved through, so the
/// grants that owner's agent holds keep working; a token first saved there has no owner.
#[tokio::test]
async fn a_token_replaced_on_the_page_keeps_its_first_owner() {
    let (_root, app) = fixture().await;
    let p = people(&app).await;
    let store = app.store.for_user(&p.alice).await.unwrap();
    store
        .put(
            "core_vault:github",
            &json!({"name":"github","revision":1,"origin":"https://github.com","value":"old","owner":p.bob}),
        )
        .await
        .unwrap();
    let save = |name: &str, value: &str| {
        crate::api::git_hosts::save_token(
            State(app.clone()),
            axum::Extension(json!({"_user_id":p.alice})),
            axum::extract::Path(name.to_owned()),
            Json(serde_json::from_value(json!({"value":value})).unwrap()),
        )
    };
    save("github", "new").await.unwrap();
    let kept = store.get("core_vault:github").await.unwrap().unwrap();
    assert_eq!(
        (kept["owner"].as_str(), kept["value"].as_str()),
        (Some(p.bob.as_str()), Some("new"))
    );
    save("github_work", "first").await.unwrap();
    assert!(store.get("core_vault:github_work").await.unwrap().unwrap()["owner"].is_null());
}

/// Runs Agent Management tool `name` in chat `sid` of `view`'s person as an approved call.
async fn agent_tool(view: &App, sid: &str, agent: &str, name: &str, args: Value) -> Result<Value> {
    let (rid, pending) = approved_call(view, sid, agent, "agent_management", name, &args).await;
    crate::tools::native::orchestration::execute(
        &Host(view),
        Call {
            sid,
            run_id: &rid,
            generation: "fixture",
            pending_id: &pending,
        },
        name,
        &args,
        CancellationToken::new(),
    )
    .await
}

/// Marks chat `target` as started from chat `from`, so the session scope admits it and only
/// the reach decides.
async fn started_from(view: &App, from: &str, target: &str) {
    let key = format!("session:{target}");
    let mut session = view.store.get(&key).await.unwrap().unwrap();
    session["started_by_session_id"] = json!(from);
    view.store.put(&key, &session).await.unwrap();
}

/// A chat no list shows (a silent one, a Chat designer's) is told by no session tool: it is
/// missing from lists and searches, and named by its id it answers like an unknown one.
#[tokio::test]
async fn a_hidden_chat_answers_every_session_tool_like_an_unknown_one() {
    const WORD: &str = "zanzibar";
    let (_root, app) = fixture().await;
    let agent = "shared_default";
    let tools = [
        "list_sessions",
        "search_sessions",
        "read_session",
        "stop_session",
        "promote_spawn",
    ];
    allow(&app, agent, "agent_management", &tools).await;
    let sid = chat_with(&app, agent).await;
    let hidden = chat_with(&app, agent).await;
    started_from(&app, &sid, &hidden).await;
    let said = json!({"type":"message","role":"assistant",
        "content":[{"type":"output_text","text":WORD}]});
    sqlx::query(
        "INSERT INTO interactions(session_id,run_id,step,item,created_at) \
         VALUES(?,'earlier','model:1',?,1)",
    )
    .bind(&hidden)
    .bind(app.store.encode_user_record(&said).unwrap())
    .execute(&app.store.pool)
    .await
    .unwrap();
    for (name, args) in [
        ("list_sessions", json!({})),
        ("search_sessions", json!({"query":WORD})),
    ] {
        let found = agent_tool(&app, &sid, agent, name, args).await.unwrap();
        assert!(found.to_string().contains(&hidden), "{name}: {found}");
    }
    let unknown = crate::uuid();
    for field in ["module_silent", "designer_hidden"] {
        let key = format!("session:{hidden}");
        let mut session = app.store.get(&key).await.unwrap().unwrap();
        for name in ["module_silent", "designer_hidden"] {
            session[name] = json!(name == field);
        }
        session["title"] = json!(WORD);
        // No ordinary write hides a chat.
        sqlx::query("UPDATE docs SET value=? WHERE key=?")
            .bind(app.store.encode_user_record(&session).unwrap())
            .bind(&key)
            .execute(&app.store.pool)
            .await
            .unwrap();
        app.store.invalidate_document(&key);
        for (name, args) in [
            ("list_sessions", json!({})),
            ("search_sessions", json!({"query":WORD})),
        ] {
            let found = agent_tool(&app, &sid, agent, name, args).await.unwrap();
            assert!(!found.to_string().contains(&hidden), "{name}: {found}");
        }
        for (name, more) in [
            ("read_session", json!({})),
            ("search_sessions", json!({"query":WORD})),
            ("stop_session", json!({})),
            ("promote_spawn", json!({"name":"A","instructions":"B"})),
        ] {
            let mut answers = Vec::new();
            for target in [&hidden, &unknown] {
                let mut args = more.clone();
                args["session_id"] = json!(target);
                let refused = agent_tool(&app, &sid, agent, name, args).await.unwrap_err();
                answers.push(refused.to_string());
            }
            assert_eq!(answers[0], answers[1], "{name} {field}");
        }
        // message_session, manage_session and watch_sessions ask these first.
        let host = Host(&app);
        let mut answers = Vec::new();
        for target in [&hidden, &unknown] {
            answers.push((
                in_scope(&host, &sid, target).await.unwrap_err().to_string(),
                session_in_reach(&host, &sid, target)
                    .await
                    .unwrap_err()
                    .to_string(),
            ));
        }
        assert_eq!(answers[0], answers[1], "{field}");
        // The chat itself still is what its own agent may name.
        session_in_reach(&host, &hidden, &hidden).await.unwrap();
        // A sub agent answers its silent parent, never a Chat designer's session.
        let child = chat_with(&app, agent).await;
        let child_key = format!("session:{child}");
        let mut session = app.store.get(&child_key).await.unwrap().unwrap();
        session["parent_session_id"] = json!(hidden);
        sqlx::query("UPDATE docs SET value=? WHERE key=?")
            .bind(app.store.encode_user_record(&session).unwrap())
            .bind(&child_key)
            .execute(&app.store.pool)
            .await
            .unwrap();
        app.store.invalidate_document(&child_key);
        let answered = in_scope(&host, &child, &hidden).await;
        assert_eq!(answered.is_ok(), field == "module_silent", "{field}");
    }
}

/// On Bob's agent list_sessions and read_session reach only Alice's chats with Bob's agents,
/// even chats that one started; her chat with her own agent reads as unavailable.
#[tokio::test]
async fn list_and_read_session_on_another_owners_agent_reach_only_that_owners_chats() {
    let (_root, app) = fixture().await;
    let p = people(&app).await;
    allow(
        &app,
        &p.bobs,
        "agent_management",
        &["list_sessions", "read_session"],
    )
    .await;
    let view = as_user(&app, &p.alice).await;
    let on_bobs = chat_with(&view, &p.bobs).await;
    let other_bobs = chat_with(&view, &p.bobs).await;
    let on_own = chat_with(&view, &p.own).await;
    for target in [&other_bobs, &on_own] {
        started_from(&view, &on_bobs, target).await;
    }
    let listed = agent_tool(&view, &on_bobs, &p.bobs, "list_sessions", json!({}))
        .await
        .unwrap();
    let ids: Vec<&str> = listed["output"]["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["session_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [other_bobs.as_str()], "{listed}");
    assert_eq!(listed["output"]["total"], 1, "{listed}");
    let read = agent_tool(
        &view,
        &on_bobs,
        &p.bobs,
        "read_session",
        json!({"session_id": other_bobs}),
    )
    .await
    .unwrap();
    assert_eq!(read["output"]["session"]["id"], json!(other_bobs), "{read}");
    let hidden = agent_tool(
        &view,
        &on_bobs,
        &p.bobs,
        "read_session",
        json!({"session_id": on_own}),
    )
    .await
    .unwrap_err();
    assert!(
        format!("{hidden:#}").contains("Session unavailable"),
        "{hidden:#}"
    );
}

/// A sign-in to the app that a chat on Bob's agent saved before the reach rule ends at that
/// chat's next browser call: the call gets no app cookie, the record is gone and the sign-in
/// itself no longer authenticates.
#[tokio::test]
async fn an_earlier_app_sign_in_ends_on_another_owners_agent() {
    let (_root, app) = fixture().await;
    let p = people(&app).await;
    let view = as_user(&app, &p.alice).await;
    let host = Host(&view);
    let on_bobs = chat_with(&view, &p.bobs).await;
    let account = view.store.account_by_id(&p.alice).await.unwrap().unwrap();
    let earlier = crate::browser::sign_in(&host, &view, &on_bobs, &account, &p.bobs, None)
        .await
        .unwrap();
    let token = earlier["cookie"].as_str().unwrap().to_owned();
    let repository = view.store.accounts_repository();
    assert!(repository
        .inspect_session(&token, crate::now())
        .await
        .unwrap()
        .is_some());
    let authority =
        crate::browser::server_authority(&host, &view, &on_bobs, "run", &json!({"action":"read"}))
            .await
            .unwrap();
    assert!(authority["cookie"].is_null(), "{authority}");
    assert!(view
        .store
        .get(&crate::browser::signed_key(&on_bobs))
        .await
        .unwrap()
        .is_none());
    assert!(repository
        .inspect_session(&token, crate::now())
        .await
        .unwrap()
        .is_none());
}

/// The view-only sign-in of a draft check is for the run that made it: a later run's call signs
/// it out instead of using it.
#[tokio::test]
async fn a_draft_sign_in_ends_with_its_run() {
    let (_root, app) = fixture().await;
    let p = people(&app).await;
    let view = as_user(&app, &p.alice).await;
    let host = Host(&view);
    let sid = chat_with(&view, "shared_default").await;
    let account = view.store.account_by_id(&p.alice).await.unwrap().unwrap();
    let run = "0d0d0d0d-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    let draft = crate::browser::sign_in(&host, &view, &sid, &account, "shared_default", Some(run))
        .await
        .unwrap();
    assert_eq!(draft["draft"], run);
    let token = draft["cookie"].as_str().unwrap().to_owned();
    let authority = crate::browser::server_authority(
        &host,
        &view,
        &sid,
        "a-later-run",
        &json!({"action":"read"}),
    )
    .await
    .unwrap();
    assert_ne!(authority["cookie"], token.as_str(), "{authority}");
    assert!(authority["draft"].is_null(), "{authority}");
    let left = view.store.accounts_repository();
    assert!(left
        .inspect_session(&token, crate::now())
        .await
        .unwrap()
        .is_none());
}

/// In a chat Alice shares with Bob on Bob's agent, Bob's "list my GitHub access" is refused:
/// the grants are hers, and the run acts for him.
#[tokio::test]
async fn the_grant_list_is_refused_in_a_shared_chat() {
    let (_root, app) = fixture().await;
    let p = people(&app).await;
    allow(&app, &p.bobs, "github", &["gh_access"]).await;
    let view = as_user(&app, &p.alice).await;
    let sid = chat_with(&view, &p.bobs).await;
    // Bob, whose agent it is, joined Alice's chat as staff. Straight into the row: a save keeps
    // the mark as it was.
    let chat = format!("session:{sid}");
    let mut session = view.store.get(&chat).await.unwrap().unwrap();
    session["conversation_privacy"] = json!("operator_reviewable");
    session["operator_joined"] = json!({p.bob.as_str(): true});
    sqlx::query("UPDATE docs SET value=? WHERE key=?")
        .bind(view.store.encode_user_record(&session).unwrap())
        .bind(&chat)
        .execute(&view.store.pool)
        .await
        .unwrap();
    let args = json!({"action":"list"});
    let (rid, pending) = approved_call(&view, &sid, &p.bobs, "github", "gh_access", &args).await;
    let mut shared = view.clone();
    shared.chat_actor = Some(p.bob.clone());
    shared.chat_access = Some(crate::shared_chat::SessionAccess {
        actor_id: p.bob.clone(),
        owner_id: p.alice.clone(),
        session_id: sid.clone(),
        agent_id: p.bobs.clone(),
        kind: crate::shared_chat::AccessKind::Staff,
        viewer: webagent_chat::controls::Viewer::level("operator"),
        history: webagent_access::chat_people::HistoryFrom::Whole,
    });
    let refused = crate::git_hosts::execute(
        &Host(&shared),
        Call {
            sid: &sid,
            run_id: &rid,
            generation: "fixture",
            pending_id: &pending,
        },
        "gh_access",
        &args,
        CancellationToken::new(),
    )
    .await
    .unwrap_err();
    assert_eq!(
        refused.to_string(),
        "invalid_arguments: Use an owner-private conversation for your GitHub or GitLab access"
    );
}

/// Runs `cf_account` connect in chat `sid` of `view`'s person as an approved, running call.
async fn cloudflare_connect(view: &App, sid: &str, agent: &str) -> Result<Value> {
    let args = json!({"action":"connect"});
    let (rid, pending) = approved_call(view, sid, agent, "cloudflare", "cf_account", &args).await;
    crate::cloudflare::execute(
        &Host(view),
        Call {
            sid,
            run_id: &rid,
            generation: "fixture",
            pending_id: &pending,
        },
        "cf_account",
        &args,
        CancellationToken::new(),
    )
    .await
}

/// Alice's own Cloudflare key is not used on Bob's agent: connect refuses the name before any
/// call to Cloudflare, opens no box and saves no account state.
#[tokio::test]
async fn connect_never_uses_a_cloudflare_key_outside_the_agents_reach() {
    let (_root, app) = fixture().await;
    let p = people(&app).await;
    allow(&app, &p.bobs, "cloudflare", &["cf_account"]).await;
    let view = as_user(&app, &p.alice).await;
    view.store
        .put(
            "core_vault:cloudflare",
            &json!({"name":"cloudflare","revision":1,"origin":"https://api.cloudflare.com",
                "value":"fixture","owner":p.alice}),
        )
        .await
        .unwrap();
    let sid = chat_with(&view, &p.bobs).await;
    let refused = cloudflare_connect(&view, &sid, &p.bobs).await.unwrap_err();
    assert_eq!(
        refused.to_string(),
        "invalid_arguments: This agent can't use the key name \"cloudflare\"; pass another credential name"
    );
    let panel = view.store.get(&format!("core_ui:{sid}")).await.unwrap();
    assert!(panel.is_none_or(|p| p["state"]["destination"] != "credential"));
}

/// With no key saved, connect opens the credential box itself, with the name, origin, label and
/// link it fixes, though `request_credential` is off; the box saves while `cf_account` is allowed.
#[tokio::test]
async fn connect_opens_the_cloudflare_box_and_its_own_permission_saves_it() {
    let (_root, app) = fixture().await;
    let p = people(&app).await;
    allow(&app, &p.own, "cloudflare", &["cf_account"]).await;
    set_tool(&app, &p.own, "request_credential", Permission::Off).await;
    let view = as_user(&app, &p.alice).await;
    let sid = chat_with(&view, &p.own).await;
    let opened = cloudflare_connect(&view, &sid, &p.own).await.unwrap();
    assert_eq!(opened["output"]["requested"], true, "{opened}");
    assert!(opened["output"]["reason"].is_string(), "{opened}");
    let panel = view.store.module_state(&format!("core_ui:{sid}")).await;
    let state = panel.unwrap()["state"].clone();
    for (field, expected) in [
        ("destination", "credential"),
        ("credential_name", "cloudflare"),
        ("credential_origin", "https://api.cloudflare.com"),
        ("credential_label", "Cloudflare API token"),
        ("requested_by", "cf_account"),
        ("actor_id", p.alice.as_str()),
    ] {
        assert_eq!(state[field], expected, "{field}");
    }
    assert!(state["credential_url"]
        .as_str()
        .unwrap()
        .starts_with("https://dash.cloudflare.com/"));
    let save = || {
        crate::tools::core_vault::save(
            State(app.clone()),
            axum::Extension(json!({"_user_id":p.alice})),
            axum::extract::Path((sid.clone(), "cloudflare".to_owned())),
            Json(
                serde_json::from_value(json!({"request_id":state["request_id"],
                    "expected_revision":0,"value":"fixture"}))
                .unwrap(),
            ),
        )
    };
    set_tool(&app, &p.own, "cf_account", Permission::Off).await;
    assert_eq!(
        save().await.unwrap_err().0,
        axum::http::StatusCode::FORBIDDEN
    );
    assert!(view
        .store
        .get("core_vault:cloudflare")
        .await
        .unwrap()
        .is_none());
    set_tool(&app, &p.own, "cf_account", Permission::Auto).await;
    save().await.unwrap();
    let saved = view.store.get("core_vault:cloudflare").await.unwrap();
    assert_eq!(saved.unwrap()["owner"], p.alice.as_str());
}

/// Sets `tool` to `permission` at every level of `agent`.
async fn set_tool(app: &App, agent: &str, tool: &str, permission: Permission) {
    let mut levels = app.store.capability_levels(agent).await.unwrap();
    for id in ["operator", "member", "visitor"] {
        let mut level = levels.levels[id].clone();
        level.tool_permissions.insert(tool.into(), permission);
        levels = app
            .store
            .save_capability_level(agent, level, levels.revision)
            .await
            .unwrap();
    }
}
