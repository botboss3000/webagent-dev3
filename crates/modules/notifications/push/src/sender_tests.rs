// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use crate::staff_requests::tests::fixture::AGENT;
use serde_json::json;

fn job(kind: &str) -> Job {
    Job {
        id: 1,
        device_id: "d1".into(),
        service: "google".into(),
        event_id: "owner:run:r:push:failed:2".into(),
        kind: kind.into(),
        urgent: false,
        place: "chat:s".into(),
        person: "p".into(),
        owner_user: Some("owner".into()),
        session_id: Some("s".into()),
        run_id: Some("r".into()),
        target: None,
        outage: None,
        event_at: 1_000,
        expires_at: 2_000,
        due_at: 1_060,
        attempts: 1,
    }
}

#[test]
fn an_unlisted_chat_never_notifies() {
    for hidden in [
        json!({"designer_hidden": "UNLISTED"}),
        json!({"designer_hidden": true}),
    ] {
        assert!(unlisted(&hidden), "{hidden}");
    }
    for listed in [
        json!({}),
        json!({"designer_hidden": null}),
        json!({"designer_hidden": false}),
    ] {
        assert!(!unlisted(&listed), "{listed}");
    }
}

#[test]
fn an_event_is_still_true_only_with_the_same_key() {
    let failed = json!({"id":"r","status":"failed","lease_epoch":2});
    assert!(still_true(
        Kind::Stopped,
        &failed,
        "owner",
        "owner:run:r:push:failed:2"
    ));
    // Resumed and failed again: another epoch, another event.
    let again = json!({"id":"r","status":"failed","lease_epoch":3});
    assert!(!still_true(
        Kind::Stopped,
        &again,
        "owner",
        "owner:run:r:push:failed:2"
    ));
    let decided = json!({"id":"r","status":"running"});
    assert!(!still_true(
        Kind::Approval,
        &decided,
        "owner",
        "owner:run:r:push:approval:c"
    ));
    // Continued: still running, and no new limit wait began.
    let running = json!({"id":"r","status":"running","push_resumed":1});
    assert!(still_true(Kind::Resumed, &running, "owner", "x"));
    for mark in [json!({"limit_wait":2}), json!({"balance_wait":{"wait":2}})] {
        let mut waiting = mark;
        waiting["status"] = json!("queued");
        assert!(!still_true(Kind::Resumed, &waiting, "owner", "x"));
    }
    let done = json!({"id":"r","status":"completed"});
    assert!(!still_true(Kind::Resumed, &done, "owner", "x"));
}

#[test]
fn three_different_failing_jobs_pause_a_service_longer_each_time() {
    let mut health = Health::default();
    health.failed(1, 100);
    health.failed(1, 100);
    health.failed(2, 100);
    assert_eq!(health.paused_until, 0, "one job failing twice counts once");
    health.failed(3, 100);
    assert_eq!(health.paused_until, 160);
    for job in 4..7 {
        health.failed(job, 200);
    }
    assert_eq!(health.paused_until, 500);
    for job in 7..13 {
        health.failed(job, 1_000);
    }
    assert_eq!(health.paused_until, 1_900);
    health.delivered();
    for job in 13..16 {
        health.failed(job, 2_000);
    }
    assert_eq!(health.paused_until, 2_060);
}

#[test]
fn failed_posts_wait_longer_each_time() {
    let mut failing = job("push.stopped");
    let waits: Vec<i64> = (1..=7)
        .map(|attempts| {
            failing.attempts = attempts;
            backoff(&failing, 0)
        })
        .collect();
    assert_eq!(waits, vec![60, 300, 900, 1800, 3600, 3600, 3600]);
}

fn body_of(step: Step) -> String {
    match step {
        Step::Send(outgoing) => {
            assert_eq!(outgoing.title, webagent_configuration::brand::name());
            assert!(outgoing.chat.is_none() && outgoing.silent);
            outgoing.body
        }
        Step::Drop(word) => format!("dropped {word}"),
        Step::Later(_) => "later".into(),
    }
}

fn a_device(on: bool) -> Device {
    Device {
        id: "d1".into(),
        user_id: "p".into(),
        service: "google".into(),
        address_digest: "x".into(),
        sealed: Vec::new(),
        key_id: "k".into(),
        proof: "p".into(),
        on,
        end_reason: None,
        ended_at: None,
        generation: "g".into(),
        auth_epoch: None,
        auth_key: "auth:x".into(),
        auth_expires: 0,
        switches: store::Switches {
            needs_you: true,
            stopped: true,
            resumed: true,
            finished: true,
            scheduled: true,
            model_problem: true,
            messages: true,
        },
        created_at: 0,
        opened_at: 0,
        sent_at: None,
        last_result: None,
    }
}

#[test]
fn messages_about_the_device_reach_it_even_after_it_ended() {
    let mut ending = job(jobs::ENDING);
    assert_eq!(
        body_of(device_step(&ending, &a_device(false), 1_000)),
        "Notifications are off on this device."
    );
    ending.place = "device".into();
    assert!(body_of(device_step(&ending, &a_device(false), 1_000))
        .starts_with("Notifications stopped here."));
    let call = job(jobs::LAST_CALL);
    assert_eq!(
        body_of(device_step(&call, &a_device(true), 1_000)),
        "Open the app on this device to keep notifications."
    );
    assert_eq!(
        body_of(device_step(&call, &a_device(false), 1_000)),
        "dropped device"
    );
    assert_eq!(
        body_of(device_step(&call, &a_device(true), 2_000)),
        "dropped late"
    );
}

#[test]
fn chat_rows_give_their_text() {
    assert_eq!(row_text(&json!({"content": "Hello"})), "Hello");
    assert_eq!(row_text(&json!({"content": {"text": "Hi"}})), "Hi");
    assert_eq!(row_text(&json!({})), "");
}

fn test_device() -> Device {
    Device {
        id: "d1".into(),
        user_id: "p".into(),
        service: "google".into(),
        address_digest: String::new(),
        sealed: Vec::new(),
        key_id: "k1".into(),
        proof: String::new(),
        on: true,
        end_reason: None,
        ended_at: None,
        generation: "g1".into(),
        auth_epoch: None,
        auth_key: "auth:x".into(),
        auth_expires: 9_000,
        switches: webagent_notifications::push::store::Switches {
            needs_you: true,
            stopped: true,
            resumed: true,
            finished: true,
            scheduled: true,
            model_problem: true,
            messages: true,
        },
        created_at: 0,
        opened_at: 0,
        sent_at: None,
        last_result: None,
    }
}

fn test_account() -> Value {
    json!({"user_id":"p","status":"active","tier_id":"administrator","access_revision":1,
        "generation":"g1"})
}

/// The facts of checks 1 to 5 that are not the device or the account.
struct Knobs {
    audience: webagent_notifications::push::Audience,
    for_staff: bool,
    origin: bool,
    expires_at: i64,
    signed_in: bool,
    key_id: &'static str,
}

/// Checks 1 to 5 over the given facts, all passing unless changed.
fn gate_with(change: impl FnOnce(&mut Device, &mut Value, &mut Knobs)) -> Option<Refusal> {
    let mut device = test_device();
    let mut account = test_account();
    let mut knobs = Knobs {
        audience: webagent_notifications::push::Audience::Administrators,
        for_staff: false,
        origin: true,
        expires_at: 2_000,
        signed_in: true,
        key_id: "k1",
    };
    change(&mut device, &mut account, &mut knobs);
    gate(&Gate {
        device: &device,
        person: "p",
        account: Some(&account),
        audience: knobs.audience,
        for_staff: knobs.for_staff,
        origin: knobs.origin,
        expires_at: knobs.expires_at,
        signed_in: knobs.signed_in,
        key_id: knobs.key_id,
        now: 1_000,
    })
}

fn dropped(word: &'static str) -> Option<Refusal> {
    Some(Refusal { word, end: None })
}

#[test]
fn every_check_passes_for_an_admitted_device() {
    assert_eq!(gate_with(|_, _, _| {}), None);
}

#[test]
fn a_device_that_is_off_or_anothers_is_refused() {
    assert_eq!(gate_with(|d, _, _| d.on = false), dropped("device"));
    assert_eq!(
        gate_with(|d, _, _| d.user_id = "q".into()),
        dropped("device")
    );
    let device = test_device();
    let gone = Gate {
        device: &device,
        person: "p",
        account: None,
        audience: webagent_notifications::push::Audience::Everyone,
        for_staff: false,
        origin: true,
        expires_at: 2_000,
        signed_in: true,
        key_id: "k1",
        now: 1_000,
    };
    assert_eq!(gate(&gone), dropped("device"));
}

#[test]
fn a_guest_test_inactive_or_unadmitted_account_is_refused() {
    let audience = Some(Refusal {
        word: "audience",
        end: None,
    });
    assert_eq!(
        gate_with(|_, a, _| a["tier_id"] = json!("anonymous")),
        audience
    );
    assert_eq!(
        gate_with(|_, a, _| a["is_test_account"] = json!(true)),
        audience
    );
    assert_eq!(
        gate_with(|_, a, _| a["status"] = json!("suspended")),
        audience
    );
    // A member outside an administrators-only audience, and any account with the audience off.
    assert_eq!(gate_with(|_, a, _| a["tier_id"] = json!("free")), audience);
    assert_eq!(
        gate_with(|_, _, g| g.audience = webagent_notifications::push::Audience::Off),
        audience
    );
    assert_eq!(gate_with(|_, _, g| g.origin = false), audience);
    // Widening the audience admits a member.
    assert_eq!(
        gate_with(|_, a, g| {
            a["tier_id"] = json!("free");
            g.audience = webagent_notifications::push::Audience::Everyone;
        }),
        None
    );
}

#[test]
fn a_request_for_staff_needs_no_audience_but_off_stops_it() {
    let member = |audience| {
        gate_with(|_, a, g| {
            a["tier_id"] = json!("free");
            g.for_staff = true;
            g.audience = audience;
        })
    };
    assert_eq!(member(Audience::Administrators), None);
    assert_eq!(member(Audience::Everyone), None);
    assert_eq!(member(Audience::Off), dropped("audience"));
    let guest = gate_with(|_, a, g| {
        a["tier_id"] = json!("anonymous");
        g.for_staff = true;
    });
    assert_eq!(guest, dropped("audience"));
}

#[test]
fn a_late_job_is_refused() {
    assert_eq!(gate_with(|_, _, g| g.expires_at = 1_000), dropped("late"));
}

#[test]
fn a_changed_account_ends_the_device() {
    assert_eq!(
        gate_with(|_, a, _| a["generation"] = json!("g2")),
        Some(Refusal {
            word: "account_changed",
            end: Some(End::AccountChanged),
        })
    );
}

#[test]
fn a_signed_out_or_revoked_sign_in_ends_the_device_unless_it_simply_ran_out() {
    assert_eq!(
        gate_with(|_, _, g| g.signed_in = false),
        Some(Refusal {
            word: "revoked",
            end: Some(End::Revoked),
        })
    );
    // Gone after its own end: an ordinary expiry, the send goes on.
    assert_eq!(
        gate_with(|d, _, g| {
            g.signed_in = false;
            d.auth_expires = 1_000;
        }),
        None
    );
}

#[test]
fn a_device_on_an_old_server_key_is_refused() {
    assert_eq!(gate_with(|_, _, g| g.key_id = "k2"), dropped("key"));
}

#[test]
fn only_somebody_in_the_chat_of_the_same_owner_may_see_it() {
    assert_eq!(may_see(Ok("owner"), "owner"), Some(true));
    // Owner changed.
    assert_eq!(may_see(Ok("other"), "owner"), Some(false));
    // Access lost: a refusal of the access read.
    let lost = anyhow::anyhow!("Session not found");
    assert_eq!(may_see(Err(&lost), "owner"), Some(false));
    // Any other error is no refusal: looked at again.
    let busy = anyhow::anyhow!("database is locked");
    assert_eq!(may_see(Err(&busy), "owner"), None);
}

#[test]
fn a_participants_daily_limited_run_in_anothers_chat_does_not_continue_by_itself() {
    let daily = |requester: Value| {
        json!({"status":"paused","error":"Daily usage limit reached for today.",
            "requester_user_id":requester})
    };
    assert!(continues(&daily(json!("owner")), "owner"));
    assert!(continues(&daily(Value::Null), "owner"));
    assert!(!continues(&daily(json!("participant")), "owner"));
    // A provider's limit is retried by the engine whoever asked.
    assert!(continues(
        &json!({"status":"running","requester_user_id":"participant"}),
        "owner"
    ));
}

#[test]
fn one_handler_per_group_at_a_time() {
    let busy: Busy = Arc::default();
    let limited = job("push.limited");
    let first = Slot::take(&busy, &limited).unwrap();
    // A second limit job of the same device waits while the first group is handled.
    assert!(Slot::take(&busy, &job("push.limited")).is_none());
    // Other kinds, and the same kind on another device, go ahead.
    let resumed = Slot::take(&busy, &job("push.resumed")).unwrap();
    // So does the notification about chats that wait for a balance.
    let mut balance = job("push.limited");
    balance.place = "balance-owner".into();
    drop(Slot::take(&busy, &balance).unwrap());
    let mut other = job("push.limited");
    other.device_id = "d2".into();
    let elsewhere = Slot::take(&busy, &other).unwrap();
    let ungrouped = Slot::take(&busy, &job("push.approval")).unwrap();
    let ungrouped_again = Slot::take(&busy, &job("push.approval")).unwrap();
    drop((resumed, elsewhere, ungrouped, ungrouped_again));
    // When the group's handler ends, its next job is handled.
    drop(first);
    assert!(Slot::take(&busy, &limited).is_some());
}

/// The notification about request `h1` for `person`.
fn help_job(person: &str, which: &str, event_at: i64) -> Job {
    Job {
        event_id: format!("ana:help:h1:push:{which}:{person}"),
        urgent: true,
        place: "needs:chat-1".into(),
        person: person.into(),
        owner_user: Some("ana".into()),
        session_id: Some("chat-1".into()),
        run_id: None,
        event_at,
        ..job("push.help")
    }
}

/// `title: body`, or the word it was dropped with.
async fn help_said(store: &StorageStore, job: &Job, device: &Device, now: i64) -> String {
    help_said_to(store, job, device, false, now).await
}

async fn help_said_to(
    store: &StorageStore,
    job: &Job,
    device: &Device,
    staff_only: bool,
    now: i64,
) -> String {
    match help_step(store, job, device, staff_only, now)
        .await
        .unwrap()
    {
        Step::Send(outgoing) => {
            assert_eq!(outgoing.chat.as_deref(), Some("chat-1"));
            assert!(!outgoing.silent);
            format!("{}: {}", outgoing.title, outgoing.body)
        }
        Step::Drop(word) => format!("dropped {word}"),
        Step::Later(at) => format!("later {}", at - now),
    }
}

/// Who may get it is read at every send, and nothing from the chat is in it.
#[tokio::test]
async fn a_former_operator_gets_no_alert() {
    let team = crate::staff_requests::tests::fixture::team().await;
    let asked = webagent_host_core::now();
    let now = i64::try_from(asked).unwrap();
    team.ask("h1", asked).await;
    let store = &team.store;
    let on = a_device(true);
    let said = "Helper: Someone in a chat asks for a person.";
    for person in ["olga", "oscar"] {
        assert_eq!(
            help_said(store, &help_job(person, "ask", now), &on, now).await,
            said
        );
    }
    assert_eq!(
        help_said(store, &help_job("olga", "remind", now), &on, now).await,
        "Helper: Someone in a chat is still waiting for a person."
    );
    // An administrator who is neither owner nor Operator, and a plain member.
    for person in ["admin", "vera"] {
        assert_eq!(
            help_said(store, &help_job(person, "ask", now), &on, now).await,
            "dropped no_access"
        );
    }
    let mut quiet = a_device(true);
    quiet.switches.needs_you = false;
    let oscar = help_job("oscar", "ask", now);
    assert_eq!(help_said(store, &oscar, &quiet, now).await, "dropped off");
    // Outside the audience the page shows no switch, so an old choice doesn't count.
    assert_eq!(help_said_to(store, &oscar, &quiet, true, now).await, said);
    // Oscar has the question to join in front of him.
    presence::seen_at("oscar", "chat-1", None, now);
    assert_eq!(help_said(store, &oscar, &on, now).await, "dropped seen");
    team.member("oscar", "member", false).await;
    assert_eq!(
        help_said(store, &oscar, &on, now).await,
        "dropped no_access"
    );

    // Asked for by the person themselves: it also comes through the quiet hours they set.
    let minute = now / 60 % 1440;
    let clock = |minute: i64| {
        let minute = minute.rem_euclid(1440);
        format!("{:02}:{:02}", minute / 60, minute % 60)
    };
    let hours = json!({"types": {}, "agents": {}, "quiet": {"on": true, "urgent": false,
        "from": clock(minute - 60), "to": clock(minute + 60)}});
    choices::write(&store.app_pool, "olga", &Choices::parse(&hours).unwrap(), 0)
        .await
        .unwrap();
    for (which, said) in [
        ("remind", "dropped quiet"),
        (
            "later",
            "Helper: Someone in a chat is still waiting for a person.",
        ),
    ] {
        let job = help_job("olga", which, now);
        assert_eq!(help_said(store, &job, &on, now).await, said, "{which}");
    }
    let olga = help_job("olga", "ask", now);
    team.help("h1", "taken", asked).await;
    assert_eq!(help_said(store, &olga, &on, now).await, "dropped handled");
    team.help("h2", "pending", asked).await;
    assert_eq!(help_said(store, &olga, &on, now).await, "dropped handled");
}

/// A shown request is closed on the device once somebody took it or it ended.
#[tokio::test]
async fn a_shown_request_for_staff_closes_when_it_no_longer_waits() {
    let team = crate::staff_requests::tests::fixture::team().await;
    let asked = webagent_host_core::now();
    let now = i64::try_from(asked).unwrap();
    team.device("olga").await;
    team.ask("h1", asked).await;
    sqlx::query("UPDATE push_job SET state='sent',result='sent',done_at=?")
        .bind(now)
        .execute(&team.store.app_pool)
        .await
        .unwrap();
    let place = vec!["needs:chat-1".to_owned()];
    let (open, closed) = handled_places(&team.store, "d-olga", now).await.unwrap();
    assert_eq!((open, closed), (place.clone(), Vec::new()));
    team.help("h1", "taken", asked).await;
    let (open, closed) = handled_places(&team.store, "d-olga", now).await.unwrap();
    assert_eq!((open, closed), (Vec::new(), place));
}

/// A message goes only to whom it is for, names the subject and never the text, and opens its
/// conversation.
#[tokio::test]
async fn a_message_notification_names_the_subject_and_opens_the_conversation() {
    use webagent_app_messages::{close, open, post, Opening, Post, Settings as Limits, Side};
    let team = crate::staff_requests::tests::fixture::team().await;
    let store = &team.store;
    let (at, limits) = (webagent_host_core::now(), Limits::live());
    let now = i64::try_from(at).unwrap();
    let opening = Opening {
        user: "vera",
        source_type: "contact",
        source_id: "",
        subject: "Invoice",
    };
    let asked = Post {
        side: Side::User,
        author: Some("vera"),
        text: "Secret",
        answer_needed: false,
        reference: "r1",
    };
    let first = open(store, &opening, &asked, &limits, at)
        .await
        .unwrap()
        .unwrap();
    let id = first.conversation.as_str();
    let said = |number: i64, person: &'static str, administrator: bool, on: bool| async move {
        let mut device = a_device(true);
        device.switches.messages = on;
        let job = Job {
            person: person.into(),
            target: Some(id.into()),
            event_id: message::event_id(number),
            ..job("push.message")
        };
        match message_step(store, &job, &device, administrator, now)
            .await
            .unwrap()
        {
            Step::Send(outgoing) => format!("{} {}", outgoing.body, outgoing.page.unwrap()),
            Step::Drop(word) => word.into(),
            Step::Later(_) => "later".into(),
        }
    };
    let asks = first.number;
    assert_eq!(
        said(asks, "admin", true, true).await,
        format!("Message for the team: Invoice /admin/messages/{id}")
    );
    assert_eq!(said(asks, "admin", true, false).await, "off");
    // No administrator any more.
    assert_eq!(said(asks, "olga", false, true).await, "no_access");

    let answer = Post {
        side: Side::Administrators,
        author: Some("admin"),
        answer_needed: true,
        reference: "r2",
        ..asked
    };
    let answered = post(store, id, &answer, &limits, at)
        .await
        .unwrap()
        .unwrap()
        .number;
    assert_eq!(said(asks, "admin", true, true).await, "handled");
    assert_eq!(
        said(answered, "vera", false, true).await,
        format!("The team needs your answer: Invoice /notifications/{id}")
    );
    assert_eq!(said(answered, "ana", false, true).await, "no_access");
    close(&store.app_pool, id, true, at).await.unwrap();
    assert_eq!(said(answered, "vera", false, true).await, "handled");
}

/// `olga`'s device and a job for the daily limit of each of her chats `talk` and `second`, both with
/// the same agent; the job of `talk` is taken.
async fn limited_chats() -> (tempfile::TempDir, Store, Job) {
    let limited = |run: &str, chat: &str| {
        json!({"id":run,"session_id":chat,"agent_id":AGENT,"status":"paused","limit_wait":1,
            "lease_epoch":1,"created_at":900,"error":"Daily usage limit reached for today."})
    };
    let (root, store) = crate::news::tests::chat(limited("r", "talk")).await;
    crate::news::tests::add_chat(&store, "second", "Second chat", &limited("r2", "second")).await;
    let pool = &store.0.core.app_pool;
    webagent_notifications::push::store::schema(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO push_device(id,user_id,service,address_digest,sealed,key_id,proof,status,\
         generation,auth_key,auth_expires,created_at,opened_at) \
         VALUES('d1','olga','google','digest',x'00','k','p','on','g','auth:d1',5000,100,100)",
    )
    .execute(pool)
    .await
    .unwrap();
    for (run, chat) in [("r", "talk"), ("r2", "second")] {
        let key = format!("run:{run}:push:limited:1");
        let event = webagent_notifications::staging::event_id("olga", &key);
        let staged = jobs::Staged {
            event_id: &event,
            kind: Kind::Limited,
            person: "olga",
            owner: "olga",
            session_id: chat,
            run_id: Some(run),
            event_at: 1_000,
            expires_at: None,
        };
        let mut conn = pool.acquire().await.unwrap();
        assert_eq!(jobs::enqueue(&mut conn, staged, 1_000).await.unwrap(), 1);
    }
    let job = jobs::take(pool, "google", 1_001).await.unwrap().unwrap();
    assert_eq!(job.session_id.as_deref(), Some("talk"));
    (root, store, job)
}

async fn limit_notice(store: &Store, job: &Job) -> String {
    let facts = chat_facts(store, job, "talk", "olga")
        .await
        .unwrap()
        .unwrap();
    group(store, job, Kind::Limited, &facts, 1_001)
        .await
        .unwrap()
        .body
}

async fn switch_agent_off(store: &Store) {
    let off =
        choices::Choices::parse(&json!({"types": {}, "agents": {AGENT: {"on": false}}})).unwrap();
    choices::write(&store.0.core.app_pool, "olga", &off, 0)
        .await
        .unwrap();
}

async fn waiting_jobs(store: &Store) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM push_job WHERE state='waiting'")
        .fetch_one(&store.0.core.app_pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_grouped_notice_leaves_out_the_chats_of_an_agent_that_is_off() {
    let (_root, store, job) = limited_chats().await;
    let named = limit_notice(&store, &job).await;
    assert!(named.contains("Second chat"), "{named}");
    assert_eq!(waiting_jobs(&store).await, 2);

    let (_root, store, job) = limited_chats().await;
    switch_agent_off(&store).await;
    let named = limit_notice(&store, &job).await;
    assert!(!named.contains("Second chat"), "{named}");
    // The job of the other chat is over, so it is not sent on its own either.
    assert_eq!(waiting_jobs(&store).await, 1);
}

#[tokio::test]
async fn a_chat_named_before_is_not_named_again_once_its_agent_is_off() {
    let (_root, store, job) = limited_chats().await;
    let pool = &store.0.core.app_pool;
    for other in jobs::take_group(pool, &job, 1_001).await.unwrap() {
        jobs::settle(pool, &other, true, "sent", 1_001)
            .await
            .unwrap();
    }
    let named = limit_notice(&store, &job).await;
    assert!(named.contains("Second chat"), "{named}");
    switch_agent_off(&store).await;
    let named = limit_notice(&store, &job).await;
    assert!(!named.contains("Second chat"), "{named}");
}

#[test]
fn a_question_gets_buttons_only_when_it_is_the_one_open_choice_of_the_run() {
    let card = json!({"run_id":"r","revision":3,"component":{"id":"p1","type":"choice",
        "authority":"user_reply","lifecycle":{},
        "data":{"prompt":"Who gets it?",
            "options":[{"id":"o1","label":"Dana"},{"id":"o2","label":"Priya"}]}}});
    let (text, found) = one_choice(std::slice::from_ref(&card), Some("r")).unwrap();
    assert_eq!(text, "Asks you: Who gets it?");
    assert_eq!(
        found,
        json!({"panel":"p1","revision":3,
            "options":[{"id":"o1","label":"Dana"},{"id":"o2","label":"Priya"}]})
    );
    assert_eq!(one_choice(std::slice::from_ref(&card), Some("s")), None);
    assert_eq!(one_choice(&[card.clone(), card.clone()], Some("r")), None);
    let mut long = card.clone();
    long["component"]["data"]["options"][0]["label"] = json!("x".repeat(31));
    assert_eq!(one_choice(&[long], Some("r")), None);
    // The buttons stand only under the whole question.
    for prompt in [
        json!(null),
        json!(" "),
        json!("y".repeat(141)),
        json!("a\nb"),
    ] {
        let mut asked = card.clone();
        asked["component"]["data"]["prompt"] = prompt;
        assert_eq!(one_choice(&[asked], Some("r")), None);
    }
    let mut done = card;
    done["component"]["lifecycle"]["user_state"] = json!("answered");
    assert_eq!(one_choice(&[done], Some("r")), None);
}

#[test]
fn only_what_the_page_keeps_shares_a_place() {
    assert_eq!(
        shared_place(false, FINISHED, Some("a")).as_deref(),
        Some("agent:finished:a")
    );
    for (alone, news, agent) in [
        (true, FINISHED, Some("a")),
        (false, choices::NEEDS, Some("a")),
        (false, FAILED, None),
    ] {
        assert_eq!(shared_place(alone, news, agent), None);
    }
}

#[test]
fn an_approval_somebody_else_asked_for_is_read_in_the_app() {
    let mut run = json!({"pending":{"name":"send_email","arguments":{"to":"x"}}});
    assert!(whole_approval(&run, "owner").is_some());
    run["requester_user_id"] = json!("owner");
    assert!(whole_approval(&run, "owner").is_some());
    run["requester_user_id"] = json!("guest");
    assert_eq!(whole_approval(&run, "owner"), None);
}

/// "Try again" stands only where the person may write and the run is over.
#[test]
fn only_what_is_over_in_the_persons_own_chat_can_be_tried_again() {
    let facts = |status: &str, helper| ChatFacts {
        session: json!({}),
        run: json!({"id": "r", "status": status}),
        title: "Trip".into(),
        helper,
        rows: Vec::new(),
        own_messages: Vec::new(),
        meta: json!({}),
        public_error: String::new(),
    };
    let own = Job {
        person: "ana".into(),
        owner_user: Some("ana".into()),
        ..job("push.stopped")
    };
    let theirs = Job {
        person: "oscar".into(),
        ..own.clone()
    };
    let buttons = |job: &Job, kind, outcome, facts: &ChatFacts| {
        single(job, kind, outcome, false, facts).buttons
    };
    let failed = facts("failed", false);
    let retry = vec!["retry", "later"];
    let error = vec!["error", "later"];
    assert_eq!(buttons(&own, Kind::Stopped, None, &failed), retry);
    assert_eq!(buttons(&theirs, Kind::Stopped, None, &failed), error);
    let could_not = Some(Outcome::CouldNot { left_open: false });
    let ended = facts("completed", false);
    assert_eq!(buttons(&own, Kind::Completed, could_not, &ended), retry);
    for other in [facts("paused", false), facts("failed", true)] {
        assert_eq!(buttons(&own, Kind::Stopped, None, &other), error);
    }
}
