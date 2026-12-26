//! Statement reduction S2 section 7: a check reads the caller's access once and hands that read
//! to its consumers; the answers and refusals stay as they were.
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use webagent_access_host_storage::AccessPolicyStore;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_access_host_storage::CapabilityStore;
use webagent_chat_host_storage::SharedChatStore;
use webagent_storage::statement_trace;

/// Every `live_access` reads the caller's membership exactly once, so statements naming
/// `agent_memberships` on the agent database count the access reads.
async fn access_reads(app: &App) -> &'static AtomicU64 {
    let counter = statement_trace::counter();
    statement_trace::attach_pool_matching(&app.store.agent_pool, counter, "agent_memberships")
        .await
        .unwrap();
    counter
}

async fn pending_file_list(app: &App, sid: &str, generation: &str) -> (String, Value) {
    let rid = queued(app, sid).await;
    running(app, &rid, generation).await;
    let mut run = app.run(&rid).await.unwrap();
    run["loaded_abilities"] = json!(["codebase_admin"]);
    let args = json!({"path":"fixture"});
    let (mode_revision, visibility, state) = ability_controls(app, sid).await.unwrap();
    let access = app
        .store
        .live_access(app.store.current_user_id(), "shared_default")
        .await
        .unwrap();
    run["pending"] = json!({
        "id":"once-pending","name":"file_list","call_id":"once-call",
        "arguments":args,"digest":digest(&args),
        "mode_revision":mode_revision,"visibility_revision":visibility["revision"],
        "ability_state_revision":state["revision"],"access_revision":access.revision,
        "state":"executing","decision":"consumed","human_approved":false
    });
    app.save(&mut run).await.unwrap();
    (rid, args)
}

#[tokio::test]
async fn the_tool_execution_check_reads_the_access_once_and_still_refuses() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    activate_codebase(&app, &sid).await;
    let (rid, args) = pending_file_list(&app, &sid, "once").await;
    let engine = app.engine();
    let reads = access_reads(&app).await;
    reads.store(0, Ordering::Relaxed);
    assert!(engine
        .foreground_authorized(&sid, &rid, "once", "file_list", &args, "once-pending")
        .await
        .unwrap());
    // One read where the check read three times (controls, its own, the model grant).
    assert_eq!(reads.load(Ordering::Relaxed), 1);
    // A permission change committed before the check is refused.
    set_tool_permission(&app, "file_list", access::Permission::Off).await;
    assert!(!engine
        .foreground_authorized(&sid, &rid, "once", "file_list", &args, "once-pending")
        .await
        .unwrap());
}

#[tokio::test]
async fn the_fresh_context_fingerprint_reads_the_access_once_and_equals_the_steps() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let engine = app.engine();
    let none = json!([]);
    let fresh = |reads: Option<&'static AtomicU64>| {
        let engine = &engine;
        let sid = &sid;
        let none = &none;
        async move {
            if let Some(reads) = reads {
                reads.store(0, Ordering::Relaxed);
            }
            engine
                .context_fingerprint_parts(
                    sid,
                    "shared_default",
                    none,
                    none,
                    none,
                    &Value::Null,
                    "admin",
                    None,
                )
                .await
                .unwrap()
        }
    };
    let reads = access_reads(&app).await;
    let (key, access_part) = fresh(Some(reads)).await;
    assert_eq!(reads.load(Ordering::Relaxed), 1, "one access read, not two");
    // The same key and access part the step's own CallContext gives.
    let access = engine
        .live_access_in("admin", &sid, "shared_default", None)
        .await
        .unwrap();
    let context = engine
        .call_context(&sid, "shared_default", "admin", &access)
        .await
        .unwrap();
    let stepped = engine
        .context_fingerprint_parts(
            &sid,
            "shared_default",
            &none,
            &none,
            &none,
            &Value::Null,
            "admin",
            Some(&context),
        )
        .await
        .unwrap();
    assert_eq!((key.clone(), access_part), stepped);
    // A permission change committed before the check moves the key.
    set_tool_permission(&app, "file_list", access::Permission::Off).await;
    assert_ne!(fresh(None).await.0, key);
}

/// The controls a merged check composes (`ability_controls_parts`, one `live_access` for the
/// session's agent, `decorate_visibility`) equal `ability_controls_for`'s for every kind of
/// caller: the owner, a member (another capability level), a revoked member and an unknown
/// account. Admitted or not, the values are identical and an error is the same error.
#[tokio::test]
async fn merged_controls_equal_ability_controls_for_every_kind_of_caller() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let member = app
        .store
        .create_user_account("once_member", "fixture-only-password-hash")
        .await
        .unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_owned();
    app.store
        .update_account_access(&member, 1, access::AccountStatus::Active, "free")
        .await
        .unwrap();
    app.store
        .assign_agent_membership(
            "admin",
            &member,
            "shared_default",
            access::Relationship::Member,
            false,
            0,
        )
        .await
        .unwrap();
    // They are in the owner's chat, or their work there would be refused whatever their level.
    share_chats(&app, true).await;
    app.store
        .register_shared_session("admin", &sid, "shared_default")
        .await
        .unwrap();
    app.store.shared_join(&sid, &member).await.unwrap();
    // The member level (and the visitor level below it) hides one ability, so the member's
    // decoration differs from the owner's.
    for id in ["visitor", "member"] {
        let levels = app.store.capability_levels("shared_default").await.unwrap();
        let mut level = levels.levels[id].clone();
        level
            .ability_exposure
            .insert("web_access".into(), access::capabilities::Exposure::Off);
        app.store
            .save_capability_level("shared_default", level, levels.revision)
            .await
            .unwrap();
    }
    let engine = app.engine();
    let agent = engine.session_agent_id(&sid).await.unwrap();
    let merged = |user: String| {
        let engine = &engine;
        let sid = &sid;
        let agent = &agent;
        async move {
            let (revision, mut visibility, state) =
                engine.ability_controls_parts(sid, &user).await?;
            let access = engine.live_access_in(&user, sid, agent, None).await?;
            access.capability_level.decorate_visibility(&mut visibility);
            anyhow::Ok((
                (revision, visibility, state),
                (access.admitted(), access.capability_level.id.clone()),
            ))
        }
    };
    let same = |user: &str| {
        let user = user.to_owned();
        let engine = &engine;
        let sid = &sid;
        let merged = &merged;
        async move {
            let old = engine.ability_controls_for(sid, &user).await;
            let new = merged(user.clone()).await;
            match (old, new) {
                (Ok(old), Ok((new, admitted))) => {
                    assert_eq!(old, new, "controls for {user}");
                    Some((new, admitted))
                }
                (Err(old), Err(new)) => {
                    assert_eq!(old.to_string(), new.to_string(), "error for {user}");
                    None
                }
                (old, new) => panic!("{user}: old {old:?} vs new {:?}", new.map(|v| v.1)),
            }
        }
    };
    let (_, (owner_admitted, owner_level)) = same("admin").await.unwrap();
    let (_, (member_admitted, member_level)) = same(&member).await.unwrap();
    assert!(owner_admitted && member_admitted);
    // The member is decorated at another capability level than the owner, and both ways agree.
    assert_ne!(owner_level, member_level);
    app.store
        .assign_agent_membership(
            "admin",
            &member,
            "shared_default",
            access::Relationship::Revoked,
            false,
            1,
        )
        .await
        .unwrap();
    let (_, (revoked_admitted, _)) = same(&member).await.unwrap();
    assert!(!revoked_admitted, "a revoked member is read, not admitted");
    assert!(
        same("nobody").await.is_none(),
        "an unknown account errors both ways"
    );
}

/// The approved-dispatch and tool-execution grants take the check's access read: the answer
/// equals the live grant's and the grant reads no access of its own.
#[tokio::test]
async fn the_model_grant_with_the_checks_access_equals_the_live_grant() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let rid = queued(&app, &sid).await;
    running(&app, &rid, "grant").await;
    let run = app.run(&rid).await.unwrap();
    let engine = app.engine();
    let access = engine
        .live_access_in("admin", &sid, "shared_default", None)
        .await
        .unwrap();
    let reads = access_reads(&app).await;
    reads.store(0, Ordering::Relaxed);
    let live = engine.run_model_authorized(&run).await;
    assert_eq!(reads.swap(0, Ordering::Relaxed), 1);
    assert_eq!(
        engine.run_model_grant_with(&run, &access).await.unwrap(),
        live
    );
    assert_eq!(reads.load(Ordering::Relaxed), 0);
    assert!(live);
}

/// Retained recall reads the caller's access once (twice before) and still checks admission.
#[tokio::test]
async fn retained_recall_reads_the_access_once() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let engine = app.engine();
    let policy = crate::tool_output::Policy {
        enabled: true,
        ..Default::default()
    };
    let mut run = json!({"id":"recall","session_id":sid,"requester_user_id":"admin",
        "input":[],"tool_context_state":{"entries":[]}});
    let reads = access_reads(&app).await;
    reads.store(0, Ordering::Relaxed);
    let restored = engine
        .restore_retained(&sid, "shared_default", &mut run, &policy)
        .await
        .unwrap();
    assert!(!restored, "nothing to restore");
    assert_eq!(reads.load(Ordering::Relaxed), 1);
}

/// Shadow sampling (handoff 35): the tool execution check answers the same whether the
/// revision shadow compares it or sampling skips it. Each answer runs under a sampler local to
/// this test (`shadow_sampling::scope`, a task-local value), so the process sampler other tests
/// use is never changed.
#[tokio::test]
async fn the_tool_execution_check_answers_the_same_with_shadow_sampling_on_and_off() {
    use webagent_engine::runtime::config::{RevisionShadow, Sampling};
    use webagent_engine::runtime::revision_shadow::Kind;
    use webagent_engine::runtime::shadow_sampling::{scope, Sampler};
    static OFF: Sampler = Sampler::new();
    static ON: Sampler = Sampler::new();
    OFF.configure(
        &RevisionShadow {
            sampling: Sampling::Off,
            ..RevisionShadow::default()
        },
        10,
        1,
    );
    ON.configure(
        &RevisionShadow {
            sampling: Sampling::Always,
            sample_every: 1000,
            ..RevisionShadow::default()
        },
        10,
        1,
    );
    // Take the due tool check, so every sampled check below is skipped.
    assert!(ON.check(Kind::ToolCheck, true, 0));
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    activate_codebase(&app, &sid).await;
    let (rid, args) = pending_file_list(&app, &sid, "sampled").await;
    let engine = app.engine();
    // The step's starting point, so the shadow really compares while sampling is off.
    let requester = app.store.current_user_id().to_owned();
    let vector = engine
        .revision_vector(&requester, &sid, "shared_default")
        .await;
    let access = engine
        .live_access_in(&requester, &sid, "shared_default", None)
        .await
        .unwrap();
    let context = engine
        .call_context(&sid, "shared_default", &requester, &access)
        .await
        .unwrap();
    let run = app.run(&rid).await.unwrap();
    crate::engine_runtime::Engine::shadow_baseline(&context, vector, &run);
    let answer = |sampler: &'static Sampler| {
        let engine = &engine;
        let (sid, rid, args) = (&sid, &rid, &args);
        async move {
            scope(
                sampler,
                engine.foreground_authorized(
                    sid,
                    rid,
                    "sampled",
                    "file_list",
                    args,
                    "once-pending",
                ),
            )
            .await
            .unwrap()
        }
    };
    assert!(answer(&OFF).await);
    assert!(answer(&ON).await);
    // A permission change committed before the check is refused either way.
    set_tool_permission(&app, "file_list", access::Permission::Off).await;
    assert!(!answer(&OFF).await);
    assert!(!answer(&ON).await);
    // The sampled checks were skipped (the countdown moved) and the others compared.
    assert_eq!(ON.waiting(Kind::ToolCheck), 997);
    assert_eq!(OFF.waiting(Kind::ToolCheck), 0);
}

/// A model grant that cannot be read between two steps is not a lost right: the step does not run
/// and the run stops with a Resume button instead of saying that access changed.
#[tokio::test]
async fn an_unreadable_access_check_does_not_end_the_run() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let rid = queued(&app, &sid).await;
    running(&app, &rid, "unreadable").await;
    // Past the model phase, whose own model choice reads the same catalog first.
    let mut run = app.run(&rid).await.unwrap();
    run["phase"] = json!("tools");
    app.save(&mut run).await.unwrap();
    let (models, _) = app.store.user_models_db("admin").await.unwrap();
    sqlx::query("ALTER TABLE docs RENAME TO docs_away")
        .execute(&models)
        .await
        .unwrap();
    execute_run(
        app.clone(),
        rid.clone(),
        "unreadable".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let run = app.run(&rid).await.unwrap();
    assert_eq!(run["status"], "stopped");
    let error = run["error"].as_str().unwrap();
    assert!(error.contains("own database failed"), "{error}");
    let (chat, _) = app.store.chat_snapshot(&sid).await.unwrap();
    let notice = chat.iter().find(|row| row["role"] == "notice").unwrap();
    assert!(notice.to_string().contains("resumable"), "{notice}");
}

/// #605: the check before a tool call answers an unreadable grant with the error, not with a
/// refusal, after reading it again; once readable the call may run.
#[tokio::test]
async fn an_unreadable_grant_is_no_refusal_of_a_tool_call() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    activate_codebase(&app, &sid).await;
    let (rid, args) = pending_file_list(&app, &sid, "unread").await;
    let (models, _) = app.store.user_models_db("admin").await.unwrap();
    sqlx::query("ALTER TABLE docs RENAME TO docs_away")
        .execute(&models)
        .await
        .unwrap();
    let engine = app.engine();
    let check =
        || engine.foreground_authorized(&sid, &rid, "unread", "file_list", &args, "once-pending");
    assert!(check().await.is_err());
    let restore = async {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        sqlx::query("ALTER TABLE docs_away RENAME TO docs")
            .execute(&models)
            .await
            .unwrap();
    };
    let (allowed, ()) = tokio::join!(check(), restore);
    assert!(allowed.unwrap(), "read again within the same check");
}

/// #605: a grant that cannot be read is neither a grant nor a refusal: recovery after a restart
/// leaves the run for its next pass.
#[tokio::test]
async fn an_unreadable_grant_is_neither_a_grant_nor_a_refusal() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let rid = queued(&app, &sid).await;
    running(&app, &rid, "unread").await;
    let (models, _) = app.store.user_models_db("admin").await.unwrap();
    let rename = |from: &'static str, to: &'static str| {
        let models = models.clone();
        async move {
            sqlx::query(&format!("ALTER TABLE {from} RENAME TO {to}"))
                .execute(&models)
                .await
                .unwrap();
        }
    };
    rename("docs", "docs_away").await;
    let run = app.run(&rid).await.unwrap();
    let engine = app.engine();
    assert!(engine.run_model_grant(&run).await.is_err());
    assert!(!engine.run_model_authorized(&run).await);
    recover(&app, true).await.unwrap();
    assert_eq!(app.run(&rid).await.unwrap()["status"], "running");
    rename("docs_away", "docs").await;
    recover(&app, true).await.unwrap();
    let run = app.run(&rid).await.unwrap();
    assert_eq!(run["status"], "queued", "{run}");
}
