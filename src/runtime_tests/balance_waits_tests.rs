//! A run waits while its payer's catalog models are refused and goes on by itself once
//! (docs/model-assignment.md, "The owner's catalog switch"). Most billing cases
//! write the connection's tables; one is told by a pretend billing program.
use super::*;
use crate::store::shared_chat::{PersonChange, SharedSessionStoreExt};
use webagent_access::chat_people;
use webagent_chat_host_storage::SharedChatStore;
use webagent_engine::balance_wait::{Retries, EXPIRY};
use webagent_models::catalog_switch::{text, CatalogReason, Reader, Stage};
use webagent_models::transport::Recorder;
use webagent_usage::catalog_calls::{unread, DRAIN_LIMIT};

impl Waiting {
    /// The run after its approved tool ran and its next model call was refused.
    async fn paused(&self) -> Value {
        self.switch(false).await;
        self.approve().await;
        let run = execute(&self.mine, self.id(), "second").await;
        assert_eq!(run["status"], "paused", "{}", run["error"]);
        run
    }
    async fn pass_at(&self, now: u64) -> usize {
        crate::access_jobs::resume_waiting_runs(&self.app, &mut Retries::default(), now)
            .await
            .unwrap()
    }
    async fn pass(&self) -> usize {
        self.pass_at(crate::now()).await
    }
    /// The numbers of the waits listed in `app.db`.
    async fn listed(&self) -> Vec<i64> {
        sqlx::query_scalar("SELECT wait FROM balance_waits ORDER BY since,run_id")
            .fetch_all(&self.app.store.app_pool)
            .await
            .unwrap()
    }
    async fn act(
        &self,
        app: &App,
        run: &str,
        action: &str,
    ) -> Result<Json<Value>, crate::ApiError> {
        command(
            State(app.clone()),
            Path((run.to_owned(), action.into())),
            Json(json!({"client_request_id":uuid()})),
        )
        .await
    }
    /// Billing is connected and charges, and its switch for the owner is `switch`: allowed, or
    /// refused for the named reason. No administrator's setting stands above it.
    async fn billing(&self, switch: Result<(), &str>) {
        let pool = &self.app.store.app_pool;
        let link = "UPDATE billing_link SET switched_on=1,first_connected_at=1,state='charging'";
        sqlx::query(link).execute(pool).await.unwrap();
        self.billing_says(switch).await;
        let store = &self.app.store;
        store.set_catalog_models(&self.owner, None).await.unwrap();
    }
    /// Billing's own switch for the owner alone.
    async fn billing_says(&self, switch: Result<(), &str>) {
        sqlx::query("INSERT OR REPLACE INTO billing_catalog_access VALUES(?,?,?,1)")
            .bind(&self.owner)
            .bind(switch.is_ok())
            .bind(switch.err().unwrap_or("used_up"))
            .execute(&self.app.store.app_pool)
            .await
            .unwrap();
    }
    /// The chat and the waiting run of a member of the agent, with their app and id.
    async fn members_wait(&self, name: &str) -> (App, String, String, String) {
        let user = reader(&self.app, name, &self.agent).await;
        let mut theirs = self.app.clone();
        theirs.store = self.app.store.for_user(&user).await.unwrap();
        let sid = chat(&theirs, &self.agent).await;
        let run = queued(&theirs, &sid).await;
        self.switch(false).await;
        let paused = execute(&theirs, &run, "first").await;
        assert_eq!(paused["status"], "paused", "{}", paused["error"]);
        (theirs, user, sid, run)
    }
}

async fn status_of(app: &App, run: &str) -> Value {
    app.run(run).await.unwrap()["status"].clone()
}

#[tokio::test]
async fn a_waiting_run_goes_on_once_when_the_switch_is_on_again() {
    let mut w = waiting().await;
    let recorder = Recorder::start(&w.app.store.app_pool, unread());
    w.mine.provider = w.mine.provider.clone().with_recorder(recorder.clone());
    let run = w.paused().await;
    assert_eq!(run["balance_wait"]["wait"], 1);
    assert_eq!(run["balance_wait"]["reason"], "NotIncluded");
    assert_eq!(run["balance_wait"]["owner"], true);
    assert_eq!(w.listed().await, [1]);
    // The chat list names it like other waiting chats, not as an error.
    let session = w.mine.store.get(&key("session", &w.sid)).await.unwrap();
    assert_eq!(session.unwrap()["flag"], "waiting");
    let notice = w.notice_row(&w.owner).await;
    assert_eq!(notice["waits"], true);
    assert_eq!(notice["resumable"], true);
    assert!(notice.get("add_credit").is_none(), "nothing is for sale");
    assert_eq!(w.pass().await, 0, "still refused");
    assert_eq!(status_of(&w.mine, w.id()).await, "paused");

    w.switch(true).await;
    assert_eq!(w.pass().await, 1);
    assert!(w.listed().await.is_empty());
    let run = w.mine.run(w.id()).await.unwrap();
    assert_eq!(run["status"], "queued");
    // As after a crash between the Resume and the removal of its row.
    sqlx::query("INSERT INTO balance_waits VALUES(?,?,?,?,1,?)")
        .bind(w.id())
        .bind(&w.owner)
        .bind(&w.owner)
        .bind(&w.agent)
        .bind(i64::try_from(crate::now()).unwrap())
        .execute(&w.app.store.app_pool)
        .await
        .unwrap();
    assert_eq!(w.pass().await, 0);
    let done = execute(&w.mine, w.id(), "third").await;
    assert_eq!(done["status"], "completed", "{}", done["error"]);
    assert!(done.get("balance_wait").is_none());
    assert_eq!(w.pass().await, 0);
    assert!(w.listed().await.is_empty(), "the run has ended");
    assert_eq!((w.webhooks().await, w.sent()), (1, 2));
    recorder.drain(DRAIN_LIMIT).await;
    let calls: i64 = sqlx::query_scalar("SELECT count(*) FROM catalog_calls")
        .fetch_one(&w.app.store.app_pool)
        .await
        .unwrap();
    assert_eq!(calls, 1, "one reply after the wait");
    let rows = json!(w.mine.store.chat_snapshot(&w.sid).await.unwrap().0).to_string();
    assert_eq!(rows.matches("Done.").count(), 1);
    w.server.abort();
}

#[tokio::test]
async fn a_second_wait_of_a_run_has_its_own_number_and_continuation() {
    let w = waiting().await;
    w.paused().await;
    w.switch(true).await;
    assert_eq!(w.pass().await, 1);
    // Refused again before its next call.
    w.switch(false).await;
    let again = execute(&w.mine, w.id(), "third").await;
    assert_eq!(again["status"], "paused");
    assert_eq!(again["balance_wait"]["wait"], 2);
    assert!(again["balance_wait"].get("resumed").is_none());
    assert_eq!(w.listed().await, [2]);
    // The first wait's request never continues the second one.
    let old = command(
        State(w.mine.clone()),
        Path((w.id().to_owned(), "resume".into())),
        Json(json!({"client_request_id":"balance-resume-7"})),
    )
    .await;
    assert_eq!(old.unwrap_err().0, StatusCode::CONFLICT);
    w.switch(true).await;
    assert_eq!(w.pass().await, 1);
    let done = execute(&w.mine, w.id(), "fourth").await;
    assert_eq!(done["status"], "completed", "{}", done["error"]);
    assert_eq!(w.sent(), 2);
    w.server.abort();
}

#[tokio::test]
async fn after_24_hours_only_a_person_resumes_it() {
    let w = waiting().await;
    let run = w.paused().await;
    let since = run["balance_wait"]["since"].as_u64().unwrap();
    w.switch(true).await;
    // A minute before the 24 hours are over it still goes on by itself; its next wait does not.
    assert_eq!(w.pass_at(since + EXPIRY - 60).await, 1);
    w.switch(false).await;
    let run = execute(&w.mine, w.id(), "refused-again").await;
    assert_eq!(run["balance_wait"]["wait"], 2);
    let since = run["balance_wait"]["since"].as_u64().unwrap();
    w.switch(true).await;
    assert_eq!(w.pass_at(since + EXPIRY).await, 0);
    assert!(w.listed().await.is_empty());
    assert_eq!(status_of(&w.mine, w.id()).await, "paused");
    // Its notice a day later says to press Resume, and no longer that it goes on.
    let mut run = w.mine.run(w.id()).await.unwrap();
    run["balance_wait"]["since"] = json!(since - EXPIRY);
    w.mine.save_override(&mut run).await.unwrap();
    let notice = w.notice_row(&w.owner).await;
    assert!(notice.get("waits").is_none());
    assert_eq!(notice["resumable"], true);
    let resumed = w.act(&w.mine, w.id(), "resume").await.unwrap();
    assert_eq!(resumed.0["status"], "queued");
    let done = execute(&w.mine, w.id(), "third").await;
    assert_eq!(done["status"], "completed", "{}", done["error"]);
    assert!(
        done.get("push_resumed").is_none(),
        "a person continued it, so nothing says it went on by itself"
    );
    w.server.abort();
}

#[tokio::test]
async fn a_stopped_or_replaced_wait_never_goes_on() {
    for how in ["cancel", "typed", "chat", "message"] {
        let w = waiting().await;
        w.paused().await;
        // A message is refused while the models are, and leaves the waiting run alone.
        assert_eq!(refusal(&w.mine, &w.sid).await.1, OWNER_TEXT);
        assert_eq!(w.listed().await, [1]);
        match how {
            "cancel" => drop(w.act(&w.mine, w.id(), "cancel").await.unwrap()),
            "typed" => {
                let body = json!({"client_message_id":uuid(),"text":"stop"});
                let sent = send(State(w.mine.clone()), Path(w.sid.clone()), Json(body)).await;
                assert!(sent.is_ok());
            }
            "chat" => {
                let stop = crate::api::session_stop::stop_session_work;
                stop(&w.mine, &w.sid, &uuid(), false).await.unwrap();
            }
            _ => {}
        }
        w.switch(true).await;
        if how == "message" {
            let new = queued(&w.mine, &w.sid).await;
            assert_ne!(new, w.id());
        }
        let run = w.mine.run(w.id()).await.unwrap();
        assert_eq!(run["status"], "cancelled", "{how}");
        assert!(run["balance_wait"].is_null(), "{how}");
        assert_eq!(w.pass().await, 0, "{how}");
        assert!(w.listed().await.is_empty(), "{how}");
        assert_eq!(status_of(&w.mine, w.id()).await, "cancelled", "{how}");
        w.server.abort();
    }
}

/// A visitor's run and the run of somebody who joined the owner's chat go on as that person; the
/// one of a person taken out of the chat does not.
#[tokio::test]
async fn other_peoples_runs_go_on_as_them() {
    let w = waiting().await;
    let (app, agent) = (&w.app, &w.agent);
    let visitor = reader(app, "waits-visitor", agent).await;
    let mut theirs = app.clone();
    theirs.store = app.store.for_user(&visitor).await.unwrap();
    let their_chat = chat(&theirs, agent).await;
    let own = queued(&theirs, &their_chat).await;

    share_chats_of(app, agent, true).await;
    let mut joined = Vec::new();
    for name in ["waits-joined", "waits-removed"] {
        let user = reader(app, name, agent).await;
        let sid = chat(&w.mine, agent).await;
        let store = &w.mine.store;
        store
            .register_shared_session(&w.owner, &sid, agent)
            .await
            .unwrap();
        let role = chat_people::PARTICIPANT;
        store
            .publish_shared_change(
                &sid,
                &user,
                &user,
                role,
                "Owner",
                PersonChange::JOINED_WHOLE,
            )
            .await
            .unwrap();
        store.shared_join(&sid, &user).await.unwrap();
        let run = queued(&w.mine, &sid).await;
        // The run is the joined person's.
        let mut record = w.mine.run(&run).await.unwrap();
        record["requester_user_id"] = json!(user);
        w.mine.save_override(&mut record).await.unwrap();
        sqlx::query("UPDATE requester_run_slots SET requester_id=? WHERE run_id=?")
            .bind(&user)
            .bind(&run)
            .execute(&app.store.app_pool)
            .await
            .unwrap();
        joined.push((user, sid, run));
    }
    w.switch(false).await;
    let paused = execute(&theirs, &own, "first").await;
    assert_eq!(paused["status"], "paused", "{}", paused["error"]);
    assert_eq!(paused["balance_wait"]["owner"], false);
    for (_, _, run) in &joined {
        let paused = execute(&w.mine, run, "first").await;
        assert_eq!(paused["status"], "paused", "{}", paused["error"]);
        assert_eq!(paused["balance_wait"]["owner"], false);
    }
    let (user, sid, removed) = &joined[1];
    assert!(w.mine.store.shared_leave(sid, user, true).await.unwrap());
    let role = chat_people::PARTICIPANT;
    w.mine
        .store
        .publish_shared_change(sid, user, user, role, "Owner", PersonChange::Removed)
        .await
        .unwrap();
    w.switch(true).await;
    assert_eq!(w.pass().await, 2);
    assert!(w.listed().await.is_empty());
    assert_eq!(status_of(&w.mine, removed).await, "paused");
    let answered = execute(&theirs, &own, "second").await;
    assert_eq!(answered["status"], "completed", "{}", answered["error"]);
    let run = &joined[0].2;
    let answered = execute(&w.mine, run, "second").await;
    assert_eq!(answered["status"], "completed", "{}", answered["error"]);
    assert_eq!(answered["requester_user_id"], json!(joined[0].0));
    w.server.abort();
}

/// Billing's reason reaches the person who pays, with the offer once credit is for sale to them,
/// and nobody else; then billing's own switch lets the run go on.
#[tokio::test]
async fn used_up_credit_is_told_to_the_payer_alone() {
    let w = waiting().await;
    let pool = &w.app.store.app_pool;
    w.billing(Err("used_up")).await;
    w.approve().await;
    let run = execute(&w.mine, w.id(), "second").await;
    assert_eq!(run["status"], "paused", "{}", run["error"]);
    assert_eq!(run["error"], READER_TEXT);
    assert_eq!(run["balance_wait"]["reason"], "UsedUp");
    let guest = reader(&w.app, "waits-reader", &w.agent).await;
    let says = |stage, can_buy| {
        let reader = Reader::Payer {
            can_buy,
            given_plus: false,
        };
        text(CatalogReason::UsedUp, stage, reader)
    };
    let notice = w.notice_row(&w.owner).await;
    assert_eq!(notice["error"], says(Stage::Paused, false));
    assert!(notice.get("add_credit").is_none());
    let offers = json!({"offers":[{"id":"credit"}],"buyers":[w.owner]}).to_string();
    sqlx::query("UPDATE billing_link SET offers=?")
        .bind(offers)
        .execute(pool)
        .await
        .unwrap();
    let notice = w.notice_row(&w.owner).await;
    assert_eq!(notice["error"], says(Stage::Paused, true));
    assert_eq!(notice["add_credit"], true);
    let theirs = w.notice_row(&guest).await;
    assert_eq!(theirs["error"], READER_TEXT);
    assert!(theirs.get("add_credit").is_none());
    // Everybody sees that it waits; Stop is for those who may control the run.
    assert_eq!(
        (&notice["waits"], &theirs["waits"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(notice["can_stop"], true);
    assert!(theirs.get("can_stop").is_none());

    // The page's own send route names the button; the text is the refused message's.
    let refused = |app: App, sid: String| async move {
        let body = json!({"client_message_id":uuid(),"text":"hello"});
        let answer = crate::api::chat::send_route(State(app), Path(sid), Json(body)).await;
        assert_eq!(answer.status(), StatusCode::CONFLICT);
        let bytes = axum::body::to_bytes(answer.into_body(), 4096)
            .await
            .unwrap();
        serde_json::from_slice::<Value>(&bytes).unwrap()
    };
    let answer = refused(w.mine.clone(), w.sid.clone()).await;
    assert_eq!(
        answer,
        json!({"error":says(Stage::Refused, true),"action":"add_credit"})
    );
    let mut theirs = w.app.clone();
    theirs.store = w.app.store.for_user(&guest).await.unwrap();
    let their_chat = chat(&theirs, &w.agent).await;
    assert_eq!(
        refused(theirs, their_chat).await,
        json!({"error":READER_TEXT})
    );

    assert_eq!(w.pass().await, 0);
    w.billing(Ok(())).await;
    assert_eq!(w.pass().await, 1);
    let done = execute(&w.mine, w.id(), "third").await;
    assert_eq!(done["status"], "completed", "{}", done["error"]);
    // Nothing the pass, the notice or the run kept names the reason to others.
    assert!(!done.to_string().contains("used up"));
    w.server.abort();
}

/// Billing holds no switch for a Free owner who never bought anything. Once it charges they read
/// that a plan or credit opens catalog models, and a run that waits goes on after the first credit.
#[tokio::test]
async fn a_free_owners_first_credit_continues_the_waiting_run() {
    let w = waiting().await;
    let store = &w.app.store;
    // Free itself does not include catalog models.
    let mut free: access::Tier =
        serde_json::from_value(store.read_access_policy().unwrap()["tiers"]["free"].clone())
            .unwrap();
    free.owner_limits.catalog_models = Some(false);
    let revision = free.revision;
    store.save_entitlement_tier(free, revision).await.unwrap();
    w.billing(Err("no_balance")).await;
    sqlx::query("DELETE FROM billing_catalog_access")
        .execute(&store.app_pool)
        .await
        .unwrap();
    w.approve().await;
    let run = execute(&w.mine, w.id(), "second").await;
    assert_eq!(run["status"], "paused", "{}", run["error"]);
    assert_eq!(run["balance_wait"]["reason"], "NoBalance");
    let reader = Reader::Payer {
        can_buy: false,
        given_plus: false,
    };
    assert_eq!(
        w.notice_row(&w.owner).await["error"],
        text(CatalogReason::NoBalance, Stage::Paused, reader)
    );
    assert_eq!(w.pass().await, 0);
    w.billing_says(Ok(())).await;
    assert_eq!(w.pass().await, 1);
    let done = execute(&w.mine, w.id(), "third").await;
    assert_eq!(done["status"], "completed", "{}", done["error"]);
    w.server.abort();
}

/// With the day's own calls used up a charged catalog model still answers and counts nothing;
/// the owner's own model is refused as before, and a run that moves to it is checked again.
#[tokio::test]
async fn charged_calls_are_outside_the_daily_calls() {
    use webagent_engine::usage_ledger::{day, record_on, used, Turn, REQUESTER};
    let w = waiting().await;
    let (mine, pool) = (&w.mine, &w.app.store.app_pool);
    own_model(mine, &w.owner, &w.agent).await;
    let mut catalog = w.app.store.model_catalog_of(&w.owner).await.unwrap();
    let roster = catalog.agent_models.get_mut(&w.agent).unwrap();
    let cloud = roster.roles[&model_selection::ModelRole::Standard]
        .entry_id
        .clone();
    roster.aliases.insert(cloud, vec!["mine".into()]);
    let revision = catalog.revision;
    let saved = w.app.store.save_model_catalog(&catalog, revision).await;
    saved.unwrap();
    let mut free: access::Tier =
        serde_json::from_value(w.app.store.read_access_policy().unwrap()["tiers"]["free"].clone())
            .unwrap();
    free.daily_turns = Some(2);
    let revision = free.revision;
    let saved = w.app.store.save_entitlement_tier(free, revision).await;
    saved.unwrap();
    let today = day(crate::now());
    for _ in 0..2 {
        let turn = Turn::default();
        record_on(pool, &w.owner, None, today, turn).await.unwrap();
    }
    let sid = chat(mine, &w.agent).await;
    let limited = refusal(mine, &sid).await;
    assert_eq!(limited.0, StatusCode::TOO_MANY_REQUESTS, "billing is off");
    let before = used(pool, REQUESTER, &w.owner, today).await.unwrap();

    w.billing(Ok(())).await;
    let id = queued(mine, &sid).await;
    let done = execute(mine, &id, "first").await;
    assert_eq!(done["status"], "completed", "{}", done["error"]);
    let after = used(pool, REQUESTER, &w.owner, today).await.unwrap();
    assert_eq!(after, before);

    // The next run waits in line when the catalog model goes: its own model is one of the 2.
    let next = queued(mine, &sid).await;
    w.billing(Err("used_up")).await;
    let limited = execute(mine, &next, "first").await;
    let limited = if limited["status"] == "queued" {
        execute(mine, &next, "second").await
    } else {
        limited
    };
    assert_eq!(limited["status"], "paused", "{}", limited["error"]);
    let error = limited["error"].as_str().unwrap();
    assert!(error.starts_with("Daily usage limit reached"), "{error}");
    assert!(limited["balance_wait"].is_null() && limited["limit_wait"].is_u64());
    // So is a new message, which starts on it.
    let own = chat(mine, &w.agent).await;
    assert_eq!(refusal(mine, &own).await.0, StatusCode::TOO_MANY_REQUESTS);
    w.server.abort();
}

/// A new message that a message or daily limit refuses leaves the run waiting, although the models
/// may run again by then.
#[tokio::test]
async fn a_message_a_limit_refuses_leaves_the_run_waiting() {
    use webagent_engine::usage_ledger::{day, record_on, Turn};
    let w = waiting().await;
    let (theirs, user, sid, run) = w.members_wait("waits-limited").await;
    w.switch(true).await;
    let (store, agent) = (&w.app.store, &w.agent);
    let messages = |limit: Option<u32>| async move {
        let levels = store.capability_levels(agent).await.unwrap();
        let mut level = levels.levels["member"].clone();
        level.daily_turns = limit;
        let saved = store.save_capability_level(agent, level, levels.revision);
        saved.await.unwrap();
    };
    let calls = |limit: Option<u32>| async move {
        let policy = store.read_access_policy().unwrap();
        let mut free: access::Tier =
            serde_json::from_value(policy["tiers"]["free"].clone()).unwrap();
        free.daily_turns = limit;
        let revision = free.revision;
        store.save_entitlement_tier(free, revision).await.unwrap();
    };
    messages(Some(1)).await;
    let refused = refusal(&theirs, &sid).await;
    assert_eq!(refused.0, StatusCode::FORBIDDEN, "{}", refused.1);
    assert_eq!(status_of(&theirs, &run).await, "paused");
    messages(None).await;
    calls(Some(1)).await;
    let turn = Turn::default();
    record_on(&store.app_pool, &user, None, day(crate::now()), turn)
        .await
        .unwrap();
    let refused = refusal(&theirs, &sid).await;
    assert_eq!(refused.0, StatusCode::TOO_MANY_REQUESTS, "{}", refused.1);
    assert_eq!(status_of(&theirs, &run).await, "paused");
    assert_eq!(w.listed().await, [1]);
    calls(None).await;
    assert_eq!(w.pass().await, 1);
    let done = execute(&theirs, &run, "second").await;
    assert_eq!(done["status"], "completed", "{}", done["error"]);
    w.server.abort();
}

/// A Resume that is refused after all is tried again after five minutes, not in every pass.
#[tokio::test]
async fn a_refused_resume_waits_before_the_next_try() {
    let w = waiting().await;
    w.paused().await;
    // The row names a payer whose models may run, while the run's own payer is still refused.
    let other = member(&w.app, "waits-other-payer", "free").await;
    let store = &w.app.store;
    store.set_catalog_models(&other, Some(true)).await.unwrap();
    sqlx::query("UPDATE balance_waits SET owner_id=?")
        .bind(&other)
        .execute(&store.app_pool)
        .await
        .unwrap();
    let mut retries = Retries::default();
    let at = crate::now();
    let mut resumed = Vec::new();
    for (after, on) in [(0, false), (60, true), (300, true)] {
        w.switch(on).await;
        let pass = crate::access_jobs::resume_waiting_runs(&w.app, &mut retries, at + after);
        resumed.push(pass.await.unwrap());
    }
    assert_eq!(resumed, [0, 0, 1]);
    w.server.abort();
}

/// A pass that cannot read the run or its person's rights keeps the row for a later one.
#[tokio::test]
async fn a_failed_read_keeps_the_row() {
    let w = waiting().await;
    let (theirs, user, _, run) = w.members_wait("waits-unread").await;
    w.switch(true).await;
    let run_key = key("run", &run);
    let rights = w.app.store.for_agent(&w.agent).await.unwrap();
    for (pool, read, write, id) in [
        (
            &theirs.store.pool,
            "SELECT value FROM docs WHERE key=?",
            "UPDATE docs SET value=? WHERE key=?",
            &run_key,
        ),
        (
            &rights.agent_pool,
            "SELECT value FROM agent_memberships WHERE user_id=?",
            "UPDATE agent_memberships SET value=? WHERE user_id=?",
            &user,
        ),
    ] {
        let kept: Vec<u8> = sqlx::query_scalar(read)
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
        for value in [vec![0], kept] {
            assert_eq!(w.listed().await, [1]);
            let broken = value.len() == 1;
            let written = sqlx::query(write).bind(value).bind(id).execute(pool).await;
            assert_eq!(written.unwrap().rows_affected(), 1);
            if broken {
                assert_eq!(w.pass().await, 0, "{read}");
            }
        }
    }
    assert_eq!(w.pass().await, 1);
    assert_eq!(status_of(&theirs, &run).await, "queued");
    w.server.abort();
}

/// While the payer is still refused, the look for closed models drops the row of someone who may
/// no longer use the agent, instead of failing on it in every pass.
#[tokio::test]
async fn a_person_without_access_is_not_looked_at_again() {
    let w = waiting().await;
    let (theirs, user, _, run) = w.members_wait("waits-left").await;
    let mut retries = Retries::default();
    let mut pass = async || {
        crate::access_jobs::resume_waiting_runs(&w.app, &mut retries, crate::now())
            .await
            .unwrap()
    };
    assert_eq!(pass().await, 0);
    assert_eq!(w.listed().await, [1]);
    // Left for good; access that may come back keeps its row until the wait is over.
    w.app.store.leave_agent(&user, &w.agent).await.unwrap();
    close_the_model(&w.app).await;
    assert_eq!(pass().await, 0);
    assert!(w.listed().await.is_empty());
    assert_eq!(status_of(&theirs, &run).await, "paused");
    w.server.abort();
}

/// Stopping a chat also ends the waiting run of a helper chat it started.
#[tokio::test]
async fn stop_ends_the_waiting_run_of_a_helper_chat() {
    let w = waiting().await;
    w.paused().await;
    let parent = chat(&w.mine, &w.agent).await;
    let receipt = json!({"result":{"session_created":true,"session_id":w.sid}});
    let id = format!("receipt:agent_message:{parent}:helper");
    w.mine.store.put(&id, &receipt).await.unwrap();
    crate::api::session_stop::stop_session_work(&w.mine, &parent, &uuid(), false)
        .await
        .unwrap();
    assert_eq!(status_of(&w.mine, w.id()).await, "cancelled");
    w.switch(true).await;
    assert_eq!(w.pass().await, 0);
    assert!(w.listed().await.is_empty());
    w.server.abort();
}

/// A model the person picked for a run that has not called one yet is refused before that call,
/// and the run waits.
#[tokio::test]
async fn a_picked_model_refused_before_the_first_call_waits() {
    let w = waiting().await;
    let mine = &w.mine;
    let sid = chat(mine, &w.agent).await;
    let id = queued(mine, &sid).await;
    let Json(controls) = chat_controls_get(State(mine.clone()), Path(sid.clone()))
        .await
        .unwrap();
    let picked = controls["models"][1]["entry_id"].as_str().unwrap();
    let body = ChatModelBody {
        entry_id: Some(picked.to_owned()),
        expected_revision: 0,
        client_request_id: uuid(),
        effort: None,
    };
    let set = chat_model_set(State(mine.clone()), Path(sid.clone()), Json(body)).await;
    set.unwrap();
    let sent = w.sent();
    w.switch(false).await;
    let run = execute(mine, &id, "first").await;
    assert_eq!(run["status"], "paused", "{}", run["error"]);
    assert_eq!(run["error"], READER_TEXT);
    assert_eq!(run["balance_wait"]["reason"], "NotIncluded");
    assert_eq!((w.sent(), w.listed().await.len()), (sent, 1));
    w.server.abort();
}

/// An outside agent gets the neutral sentence, also when the person it acts for pays.
#[tokio::test]
async fn an_outside_agent_is_never_told_the_payers_reason() {
    use crate::api::outside_port::Chats;
    use webagent_outside_protocols::{ChatPort, OutsideMessage};
    let w = waiting().await;
    let mut connection = connected(&w.app, webagent_outside_agents::Way::A2a).await;
    connection.user_id.clone_from(&w.owner);
    connection.agent_id.clone_from(&w.agent);
    let sid = chat(&w.mine, &w.agent).await;
    w.switch(false).await;
    // The person reads the reason in the same chat.
    assert_eq!(refusal(&w.mine, &sid).await.1, OWNER_TEXT);
    let message = OutsideMessage {
        ask_id: "ask",
        text: "hello",
        files: &[],
    };
    let Err(refused) = Chats.send(&w.mine, &connection, &sid, message).await else {
        panic!("asked without a model");
    };
    assert_eq!(refused.1, READER_TEXT);
    w.server.abort();
}

/// The tools that write to other chats answer with the neutral sentence, also for the payer.
#[tokio::test]
async fn a_tool_result_never_holds_the_payers_reason() {
    use crate::session_messaging::{execute as call, preflight};
    let w = waiting().await;
    let mine = &w.mine;
    w.billing(Ok(())).await;
    let target = chat(mine, &w.agent).await;
    for (name, args) in [
        ("start_spawn", json!({"text":"Do this"})),
        ("start_session", json!({"text":"Do this"})),
        (
            "message_session",
            json!({"text":"Do this","session_id":target}),
        ),
    ] {
        w.billing_says(Ok(())).await;
        // An answered message before the run: `start_session` then forks the chat.
        let sid = chat(mine, &w.agent).await;
        // `message_session` reaches the chats this one started.
        let mut started = mine.store.get(&key("session", &target)).await;
        let session = started.as_mut().unwrap().as_mut().unwrap();
        session["started_by_session_id"] = json!(sid);
        let saved = mine.store.put(&key("session", &target), session).await;
        saved.unwrap();
        let answered = queued(mine, &sid).await;
        assert_eq!(
            execute(mine, &answered, "first").await["status"],
            "completed"
        );
        let id = queued(mine, &sid).await;
        running(mine, &id, "calls").await;
        let mut run = mine.run(&id).await.unwrap();
        let pending = uuid();
        run["pending"] = json!({"id":pending,"call_id":uuid(),"name":name,"arguments":args,
            "state":"requested"});
        preflight(mine, &mut run, name, &args).await.unwrap();
        let pending = run["pending"]["id"].as_str().unwrap_or(&pending).to_owned();
        run["pending"]["human_approved"] = json!(true);
        run["pending"]["state"] = json!("executing");
        mine.save(&mut run).await.unwrap();
        w.billing_says(Err("used_up")).await;
        let cancel = CancellationToken::new();
        let refused = call(mine, &sid, &id, "calls", &pending, name, &args, cancel).await;
        assert_eq!(refused.unwrap_err().to_string(), READER_TEXT, "{name}");
    }
    w.server.abort();
}

/// Tools that ask a model of their own through a media lane answer with the neutral sentence too,
/// while the same person's own request to a media lane is told the reason.
#[tokio::test]
async fn a_media_lane_tool_result_never_holds_the_payers_reason() {
    use crate::api::media_lane::{lane_answer, lane_run};
    use crate::model_selection::ModelRole;
    use crate::tools::native::{orchestration, Call};
    let w = waiting().await;
    let mine = &w.mine;
    w.billing(Ok(())).await;
    let (ability, name) = ("agent_management", "run_optimizer");
    crate::personal_reach_moved_tests::allow(&w.app, &w.agent, ability, &[name]).await;
    // A new agent starts with this tool off; its owner switches it on.
    let store = mine.store.for_agent(&w.agent).await.unwrap();
    let mut abilities = store.agent_abilities().await.unwrap();
    abilities["tool_modes"][name] = json!("loaded");
    let revision = abilities["revision"].as_u64().unwrap();
    let saved = store.save_agent_abilities(&abilities, revision).await;
    saved.unwrap();
    // Scout has no decision model, so it asks the Helper: the catalog model.
    let mut catalog = w.app.store.model_catalog_of(&w.owner).await.unwrap();
    let models = catalog.agent_models.get_mut(&w.agent).unwrap();
    let standard = models.roles[&ModelRole::Standard].clone();
    models.roles.insert(ModelRole::Helper, standard);
    let revision = catalog.revision;
    let saved = w.app.store.save_model_catalog(&catalog, revision).await;
    saved.unwrap();

    let sid = chat(mine, &w.agent).await;
    let state = json!({"revision":1,"active":["base",ability],"suppressed":[]});
    let active = key("session_ability_state", &sid);
    mine.store.put(&active, &state).await.unwrap();
    let id = queued(mine, &sid).await;
    running(mine, &id, "calls").await;
    let args = json!({"prompt":"Answer the question.","purpose":"Short answers"});
    let pending = uuid();
    let mut run = mine.run(&id).await.unwrap();
    run["loaded_abilities"] = json!(["base", ability]);
    run["pending"] = json!({"id":pending,"call_id":uuid(),"name":name,"arguments":args,
        "state":"executing","human_approved":true});
    mine.save(&mut run).await.unwrap();
    w.billing_says(Err("used_up")).await;

    let reader = Reader::Payer {
        can_buy: false,
        given_plus: false,
    };
    let reason = text(CatalogReason::UsedUp, Stage::Refused, reader);
    let direct = match lane_run(mine, &sid, ModelRole::Standard).await {
        Ok(lane) => {
            let input = vec![json!({"role":"user","content":"hello"})];
            lane_answer(mine, &lane, input, "Answer briefly.")
                .await
                .map(|_| ())
        }
        Err(error) => Err(error),
    };
    assert_eq!(direct.unwrap_err().1, reason);

    let call = Call {
        sid: &sid,
        run_id: &id,
        generation: "calls",
        pending_id: &pending,
    };
    let host = crate::tools::native_host::Host(mine);
    let refused = orchestration::execute(&host, call, name, &args, CancellationToken::new()).await;
    assert_eq!(refused.unwrap_err().to_string(), READER_TEXT);

    let output: Vec<String> = (1..=200).map(|line| format!("entry {line}")).collect();
    let mut content = json!({"status":"success","output":output.join("\n")});
    let engine = mine.engine();
    engine
        .scout(&id, "shell", "refund policy", &mut content)
        .await;
    assert_eq!(content["scout"]["picked_by"], "none");
    let why = content["scout"]["reason"].as_str().unwrap();
    assert!(why.contains(READER_TEXT), "{why}");
    assert!(!why.contains(reason), "{why}");
    w.server.abort();
}

/// The whole wait as billing causes it: its messages refuse the run, offer credit to the payer
/// once they are a listed buyer whose buying is not paused, and let the run go on once.
#[cfg(feature = "server-bins")]
#[tokio::test]
async fn billings_own_messages_pause_a_run_and_continue_it_once() {
    use crate::billing_moved_tests::{pretend::Pretend, World};
    let w = waiting().await;
    let guest = reader(&w.app, "waits-reader", &w.agent).await;
    let root = tempfile::tempdir().unwrap();
    let mut world = World::over(root, w.app.clone(), w.owner.clone()).await;
    // The runs read the real clock, so the connection does too.
    world.hub.set_clock(None);
    let billing = Pretend::bind(&world.socket());
    world.start();
    let mut conn = world.connect(&billing, "charging").await;
    let store = &w.app.store;
    store.set_catalog_models(&w.owner, None).await.unwrap();
    let now = i64::try_from(crate::now()).unwrap();
    let switch =
        |allowed, reason| json!({"user":w.owner.clone(),"allowed":allowed,"reason":reason});
    let sale = |buyers: Vec<&String>| {
        json!({"test_mode":true,"buyers":buyers,"offers":[{"code":"credit_5","kind":"credit",
            "label":"$5 credit","renews":false}]})
    };
    let summary = |as_of: i64, blocked: bool| {
        json!({"user":w.owner.clone(),"as_of":as_of,"source":"none","allowance_cents":0,
            "allowance_used_cents":0,"credit_cents":0,"owed_cents":0,"ready_cents":0,
            "period_ends":null,"renewal":"none","renewal_at":null,"purchases_blocked":blocked})
    };
    let says = |can_buy| {
        let reader = Reader::Payer {
            can_buy,
            given_plus: false,
        };
        text(CatalogReason::UsedUp, Stage::Paused, reader)
    };

    let set = conn
        .request("set_catalog_access", switch(false, "used_up"))
        .await;
    assert_eq!(set["result"], "applied", "{set}");
    w.approve().await;
    let run = execute(&w.mine, w.id(), "second").await;
    assert_eq!(run["status"], "paused", "{}", run["error"]);
    assert_eq!(run["error"], READER_TEXT);
    assert_eq!(run["balance_wait"]["reason"], "UsedUp");
    assert_eq!(w.listed().await, [1]);

    // Who may buy, whether their buying is paused, and whether the payer is offered credit.
    for (step, (buyers, blocked, offered)) in [
        (vec![&guest], false, false),
        (vec![&guest, &w.owner], false, true),
        (vec![&guest, &w.owner], true, false),
        (vec![&guest, &w.owner], false, true),
    ]
    .into_iter()
    .enumerate()
    {
        let sold = conn.request("offers", sale(buyers)).await;
        assert_eq!(sold["ok"], true, "{sold}");
        let as_of = now + i64::try_from(step).unwrap();
        let told = conn
            .request("set_plan_summary", summary(as_of, blocked))
            .await;
        assert_eq!(told["ok"], true, "{told}");
        let notice = w.notice_row(&w.owner).await;
        assert_eq!(notice["error"], says(offered), "step {step}");
        assert_eq!(notice["add_credit"] == true, offered, "step {step}");
        let theirs = w.notice_row(&guest).await;
        assert_eq!(theirs["error"], READER_TEXT);
        assert!(theirs.get("add_credit").is_none());
    }

    assert_eq!(w.pass().await, 0, "still refused");
    let set = conn
        .request("set_catalog_access", switch(true, "none"))
        .await;
    assert_eq!(set["result"], "applied", "{set}");
    assert_eq!(w.pass().await, 1);
    assert_eq!(w.pass().await, 0);
    let done = execute(&w.mine, w.id(), "third").await;
    assert_eq!(done["status"], "completed", "{}", done["error"]);
    assert_eq!(w.pass().await, 0);
    assert!(w.listed().await.is_empty());
    // One answer before the wait, one after it, and the approved tool ran once.
    assert_eq!((w.webhooks().await, w.sent()), (1, 2));
    w.server.abort();
}

/// Marks the catalog's only model "Administrators only".
async fn close_the_model(app: &App) {
    use crate::platform_catalog::Mutation;
    let roster = app.store.platform_roster().await.unwrap().unwrap();
    let mut entries = roster.draft;
    entries.get_mut("cloud").unwrap().administrators_only = true;
    let (store, revision) = (&app.store, roster.revision);
    for (at, operation) in [
        (revision, Mutation::Draft { entries }),
        (revision + 1, Mutation::Publish { rollback: None }),
    ] {
        let saved = store.mutate_platform_roster(at, operation, "admin").await;
        saved.unwrap();
    }
}

/// A run whose only model was closed to its payer while it waited stops with the sentence about
/// the model: with the balance back, and without it, where it is looked at once for each change
/// of the catalog.
#[tokio::test]
async fn a_waiting_run_whose_model_is_closed_stops() {
    for balance_back in [true, false] {
        let w = waiting().await;
        w.billing(Err("used_up")).await;
        w.approve().await;
        let run = execute(&w.mine, w.id(), "second").await;
        assert_eq!(run["balance_wait"]["reason"], "UsedUp");
        let mut retries = Retries::default();
        let mut pass = async || {
            crate::access_jobs::resume_waiting_runs(&w.app, &mut retries, crate::now())
                .await
                .unwrap()
        };
        assert_eq!(pass().await, 0);
        assert_eq!(status_of(&w.mine, w.id()).await, "paused");
        close_the_model(&w.app).await;
        if balance_back {
            w.billing_says(Ok(())).await;
        }
        assert_eq!(pass().await, 0);
        let run = w.mine.run(w.id()).await.unwrap();
        assert_eq!(run["status"], "stopped", "{balance_back}: {}", run["error"]);
        assert!(run["balance_wait"].is_null());
        assert_eq!(run["catalog_refusal"]["reason"], "AdminsOnly");
        assert!(w.listed().await.is_empty());
        let said = crate::shared_projection::payer_sentence(&w.mine, &run, &w.owner).await;
        let payer = Reader::Payer {
            can_buy: false,
            given_plus: false,
        };
        let expected = text(CatalogReason::AdminsOnly, Stage::Refused, payer);
        assert_eq!(said.unwrap(), expected);
        assert_eq!(w.sent(), 1);
        w.server.abort();
    }
}

/// A limited run that nobody but an administrator may continue stops instead of being tried
/// again and again.
#[tokio::test]
async fn a_limited_run_whose_model_is_closed_stops() {
    use webagent_engine::due::{passed, set, LIMIT_RESUME};
    let w = waiting().await;
    let sid = chat(&w.mine, &w.agent).await;
    let id = queued(&w.mine, &sid).await;
    let mut run = w.mine.run(&id).await.unwrap();
    run["status"] = json!("paused");
    run["error"] = json!("Daily usage limit reached: it resets at 00:00 UTC.");
    w.mine.save_override(&mut run).await.unwrap();
    close_the_model(&w.app).await;
    let (pool, at) = (&w.app.store.app_pool, crate::now());
    set(pool, &w.owner, LIMIT_RESUME, Some(at)).await.unwrap();
    let resumed = crate::access_jobs::resume_limited_runs(&w.app, at).await;
    assert_eq!(resumed.unwrap(), 0);
    assert_eq!(status_of(&w.mine, &id).await, "stopped");
    let due = passed(pool, LIMIT_RESUME, u64::MAX / 2).await.unwrap();
    assert!(due.is_empty() && w.listed().await.is_empty());
    w.server.abort();
}
